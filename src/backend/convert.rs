// Image conversion, delegated to ImageMagick, which converts by the destination's own extension and
// strips every profile and comment in the same pass. One tool does both halves, so there is no
// second one here: that is hard rule 1's first question answered.
use std::path::Path;

const MAGICK: &str = "magick";
pub fn available() -> bool {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':')
        .filter(|d| !d.is_empty())
        .any(|d| Path::new(d).join(MAGICK).is_file())
}

// Without this magick expands a % in either name as an image property, so "50%off.jpg" was written
// as "500ff.jpg". -read is the input form that honours it; a bare input name is expanded first.
const LITERAL: [&str; 2] = ["-define", "filename:literal=true"];

// Stripping drops the EXIF block the rotation tag lives in, so the pixels are turned first: without
// that a portrait photo came out on its side. The last pair clears the tag where a format keeps one.
const STRIP: [&str; 4] = ["-auto-orient", "-strip", "-orient", "Undefined"];

// No format argument: magick reads the codec off dest's extension, so a second source of truth for
// the same fact would only be something to disagree with.
pub fn argv(input: &Path, dest: &Path, strip: bool) -> Vec<String> {
    let mut a = vec![MAGICK.to_string()];
    a.extend(LITERAL.map(String::from));
    a.extend(["-read".to_string(), input.to_string_lossy().to_string()]);
    if strip {
        a.extend(STRIP.map(String::from));
    }
    a.push(dest.to_string_lossy().to_string());
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_argv_names_magick_and_carries_strip_only_when_it_was_asked_for() {
        let plain = argv(Path::new("/x/a.heic"), Path::new("/x/a.jpg"), false);
        assert_eq!(plain, vec!["magick", "-define", "filename:literal=true", "-read", "/x/a.heic", "/x/a.jpg"]);
        let stripped = argv(Path::new("/x/a.heic"), Path::new("/x/a.jpg"), true);
        assert_eq!(stripped, vec!["magick", "-define", "filename:literal=true", "-read", "/x/a.heic",
                                  "-auto-orient", "-strip", "-orient", "Undefined", "/x/a.jpg"]);
        // No format flag anywhere: the destination's own extension is what magick reads.
        assert!(!plain.iter().any(|s| s == "-format"));
    }

    // Sample output: "40x20". Empty when magick could not read the file.
    fn size_of(image: &Path) -> String {
        let out = std::process::Command::new(MAGICK).args(["identify", "-format", "%wx%h"]).arg(image).output().expect("magick identify runs");
        String::from_utf8_lossy(&out.stdout).to_string()
    }

    // Runs the real tool on the two inputs the old argv got wrong. The fixture is a 40x20 JPEG given
    // the EXIF rotation tag a phone writes for a portrait shot, under a name with a percent sign in it.
    #[test]
    fn a_real_convert_keeps_a_percent_name_and_turns_the_pixels_before_stripping() {
        if !available() {
            std::io::Write::write_all(&mut std::io::stderr(), b"SKIP backend::convert::tests::a_real_convert_keeps_a_percent_name_and_turns_the_pixels_before_stripping: no magick on this box\n").ok();
            return;
        }
        let d = crate::backend::testdir::TestDir::new("convertreal");
        let plain = d.join("plain.jpg");
        let made = std::process::Command::new(MAGICK).args(["-size", "40x20", "xc:red"]).arg(&plain).status().expect("magick runs");
        assert!(made.success(), "magick could not make the fixture");
        // One IFD entry, tag 0x0112 Orientation, SHORT, value 6: the top of the picture is on the right.
        let tiff: &[u8] = b"II*\x00\x08\x00\x00\x00\x01\x00\x12\x01\x03\x00\x01\x00\x00\x00\x06\x00\x00\x00\x00\x00\x00\x00";
        let jpeg = std::fs::read(&plain).expect("the fixture");
        let mut tagged = jpeg[..2].to_vec();
        tagged.extend([0xff, 0xe1, 0, (tiff.len() + 8) as u8]);
        tagged.extend(b"Exif\0\0");
        tagged.extend(tiff);
        tagged.extend(&jpeg[2..]);
        let input = d.join("50%off.jpg");
        std::fs::write(&input, tagged).expect("the tagged fixture");

        let kept = d.join("50%off.png");
        let a = argv(&input, &kept, false);
        assert!(std::process::Command::new(&a[0]).args(&a[1..]).status().expect("magick runs").success());
        assert!(kept.is_file(), "the percent sign was expanded out of the name: {:?}", std::fs::read_dir(d.path()).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>());
        assert_eq!(size_of(&kept), "40x20", "a plain convert moves no pixels");

        let stripped = d.join("stripped.jpg");
        let a = argv(&input, &stripped, true);
        assert!(std::process::Command::new(&a[0]).args(&a[1..]).status().expect("magick runs").success());
        assert_eq!(size_of(&stripped), "20x40", "the rotation tag was dropped without turning the pixels");
    }
}
