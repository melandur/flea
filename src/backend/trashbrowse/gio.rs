// The Trash browser's two GIO readers: `gio trash --list`, and `gio info` over many items in one
// process. One process per item was most of a review's wall time: measured 2026-12-02 on this box,
// 50 single calls took 435 ms and one call over 300 URIs took 189 ms.
use super::{Detail, Item};
use crate::backend::trashdelete::Reviewed;
use crate::backend::trashmanifest::{Cancellation, Records};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Output};

const GIO_TIMEOUT: &str = "10s";
const ATTRIBUTES: &str = "--attributes=standard::size,standard::type,trash::deletion-date,id::file,id::filesystem,standard::icon,standard::target-uri";
// URIs per `gio info`, so one call stays far inside GIO_TIMEOUT and the argument limit.
pub(super) const CHUNK: usize = 128;

fn run(args: &[&str]) -> Result<Output, String> {
    let output = Command::new("timeout")
        .env("LC_ALL", "C")
        .args(["--kill-after=1s", GIO_TIMEOUT, "gio"])
        .args(args)
        .output()
        .map_err(|e| format!("Could not run the Trash helper: {}", e))?;
    if !output.status.success() && matches!(output.status.code(), Some(124 | 137)) {
        return Err("The GIO Trash request timed out.".into());
    }
    Ok(output)
}
pub(super) fn gio(args: &[&str]) -> Result<String, String> {
    let output = run(args)?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).lines().last().unwrap_or("gio failed").to_string());
    }
    String::from_utf8(output.stdout).map_err(|_| "GIO returned invalid text.".into())
}

// Sample input: "trash:///a.txt\t/home/gm/a.txt\n"; malformed framing must not silently lose an item.
pub(super) fn parse_list(text: &str) -> Result<Vec<Item>, String> {
    let mut items = Vec::new();
    for line in text.lines() {
        let (uri, original) = line.split_once('\t').ok_or("GIO returned an unreadable Trash listing.")?;
        if !uri.starts_with("trash:///") || uri.len() <= "trash:///".len() || !original.starts_with('/') {
            return Err("GIO returned an invalid Trash identity.".into());
        }
        items.push(Item { uri: uri.into(), original: original.into() });
    }
    items.sort_by(|a, b| a.uri.cmp(&b.uri));
    if items.windows(2).any(|pair| pair[0].uri == pair[1].uri) {
        return Err("GIO returned duplicate Trash identities.".into());
    }
    Ok(items)
}
pub(super) fn list() -> Result<Vec<Item>, String> {
    parse_list(&gio(&["trash", "--list"])?)
}

// Sample input, gio info: "  standard::size: 123\n  trash::deletion-date: 2026-09-08T10:00:00".
pub(super) fn attribute<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines().find_map(|line| line.trim_start().strip_prefix(name).and_then(|rest| rest.strip_prefix(": ")))
}
fn parse(item: &Item, text: &str) -> Result<Detail, String> {
    let size = attribute(text, "standard::size").and_then(|s| s.parse().ok()).ok_or("GIO did not report Trash item size.")?;
    let identity = match (attribute(text, "id::filesystem"), attribute(text, "id::file")) {
        (Some(fs), Some(file)) if !fs.is_empty() && !file.is_empty() => format!("{}:{}", fs, file),
        _ => String::new(),
    };
    let backing = attribute(text, "standard::target-uri").and_then(|uri| uri.strip_prefix("file://")).and_then(|path| {
        Reviewed::inspect(PathBuf::from(crate::paths::percent_decode(path)), attribute(text, "id::file").unwrap_or("")).ok()
    });
    Ok(Detail {
        backing,
        item: item.clone(),
        size,
        deleted: attribute(text, "trash::deletion-date").unwrap_or("").into(),
        identity,
        directory: attribute(text, "standard::type") == Some("2"),
        icon: attribute(text, "standard::icon").unwrap_or("").split(", ").next().unwrap_or("").into(),
    })
}
pub(super) fn detail(item: &Item) -> Result<Detail, String> {
    parse(item, &gio(&["info", "--nofollow-symlinks", ATTRIBUTES, &item.uri])?)
}

// Sample input: "type: regular\nuri: trash:///a\nattributes:\n  standard::size: 12\n", once per item
// asked about; an item gio could not read prints nothing here and its error on stderr.
fn blocks(text: &str) -> HashMap<&str, String> {
    let mut blocks: HashMap<&str, String> = HashMap::new();
    let mut current = None;
    for line in text.lines() {
        if let Some(uri) = line.strip_prefix("uri: ") {
            current = (!blocks.contains_key(uri)).then_some(uri);
            blocks.entry(uri).or_default();
        } else if let (Some(uri), true) = (current, line.starts_with("  ")) {
            let block = blocks.get_mut(uri).expect("the block was entered with its uri line");
            block.push_str(line);
            block.push('\n');
        }
    }
    blocks
}

// Every item's detail in order, one `gio info` per CHUNK. An item with no readable block of its own
// (gone, unreadable, or printed under another spelling of its URI) is asked about alone, so it fails
// with exactly the error the one-at-a-time reader gave. So is every item of a chunk gio answered in
// invalid text, ran out of GIO_TIMEOUT on, or died part way through: a block cut short could read
// as an item without its identity, and a slow provider keeps the bound per item it always had.
pub(super) fn details(items: &[Item], cancel: &Cancellation) -> Result<Vec<Detail>, String> {
    let mut out = Vec::with_capacity(items.len());
    for chunk in items.chunks(CHUNK) {
        cancel.check()?;
        let mut args = vec!["info", "--nofollow-symlinks", ATTRIBUTES];
        args.extend(chunk.iter().map(|item| item.uri.as_str()));
        let text = match run(&args) {
            Ok(output) if output.status.code().is_some() => String::from_utf8(output.stdout).unwrap_or_default(),
            _ => String::new(),
        };
        let blocks = blocks(&text);
        for item in chunk {
            cancel.check()?; // a superseded request stops between single-item fallbacks too
            out.push(match blocks.get(item.uri.as_str()) {
                Some(block) => parse(item, block).or_else(|_| detail(item))?,
                None => detail(item)?,
            });
        }
    }
    Ok(out)
}

// A manifest's records a chunk at a time, each beside its item's current detail. `each` answering
// false stops the walk, and the walk answers whether it reached the end.
pub(super) fn each_detailed(records: &Records, cancel: &Cancellation,
    mut each: impl FnMut(&str, Detail) -> Result<bool, String>) -> Result<bool, String> {
    let mut offset = records.start();
    loop {
        let mut texts = Vec::new();
        while texts.len() < CHUNK {
            cancel.check()?;
            match records.next(&mut offset)? {
                Some(bytes) => texts.push(super::record_text(bytes)?),
                None => break,
            }
        }
        if texts.is_empty() { return Ok(true); }
        let items = texts.iter().map(|text| super::record_item(text)).collect::<Result<Vec<_>, _>>()?;
        for (text, current) in texts.iter().zip(details(&items, cancel)?) {
            if !each(text, current)? { return Ok(false); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_answer_splits_into_a_block_per_uri_and_keeps_only_attribute_lines() {
        let text = "type: directory\nsize:  50\nuri: trash:///a\nattributes:\n  standard::size: 50\n  standard::type: 2\n\
            type: regular\nuri: trash:///b%20c\nattributes:\n  standard::size: 7\n";
        let blocks = blocks(text);
        assert_eq!(blocks.len(), 2);
        assert_eq!(attribute(&blocks["trash:///a"], "standard::size"), Some("50"));
        assert_eq!(attribute(&blocks["trash:///a"], "standard::type"), Some("2"));
        assert_eq!(blocks["trash:///b%20c"], "  standard::size: 7\n");
        assert!(!blocks["trash:///b%20c"].contains("type: regular"));
    }
    #[test]
    fn a_uri_printed_twice_keeps_its_first_block_whole() {
        let blocks = blocks("uri: trash:///a\n  standard::size: 1\nuri: trash:///a\n  standard::size: 2\n");
        assert_eq!(blocks["trash:///a"], "  standard::size: 1\n");
    }
    #[test]
    fn a_block_without_a_size_is_refused_rather_than_read_as_empty() {
        let item = Item { uri: "trash:///a".into(), original: "/a".into() };
        assert!(parse(&item, "  standard::type: 1\n").is_err());
        let read = parse(&item, "  standard::size: 3\n  id::filesystem: fs\n  id::file: 9\n  standard::icon: text-plain, text-x-generic\n").unwrap();
        assert_eq!((read.size, read.identity.as_str(), read.icon.as_str(), read.directory), (3, "fs:9", "text-plain", false));
        assert!(read.backing.is_none());
    }
}
