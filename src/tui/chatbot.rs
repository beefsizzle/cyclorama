//! Everything that goes to the chatbot and comes back from it.

use std::fs::File;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use cyclorama::bake::Recipe;

/// The prompt, from the quoted part of the file for people who do it by hand.
pub fn prompt() -> String {
    let file = include_str!("../../prompts/convert_wallpaper.md");
    let quoted = file.lines().filter_map(|line| line.strip_prefix('>'));
    let lines: Vec<_> = quoted.map(|l| l.strip_prefix(' ').unwrap_or(l)).collect();
    lines.join("\n")
}

/// Copies a PNG file. Returns `false` if `wl-copy` isn't installed.
pub fn copy_picture(path: &Path) -> io::Result<bool> {
    let mut command = Command::new("wl-copy");
    command.args(["--type", "image/png"]).stdin(File::open(path)?);
    wl_copy(command, None)
}

/// Copies text, through the terminal if `wl-copy` isn't installed. Not every terminal allows
/// that, and there is no way to tell: then it returns `false`.
pub fn copy_text(text: &str) -> io::Result<bool> {
    let mut command = Command::new("wl-copy");
    command.args(["--type", "text/plain;charset=utf-8"]).stdin(Stdio::piped());
    if wl_copy(command, Some(text))? {
        return Ok(true);
    }
    let mut terminal = io::stdout();
    write!(terminal, "\x1b]52;c;{}\x07", base64(text.as_bytes()))?;
    terminal.flush()?;
    Ok(false)
}

fn wl_copy(mut command: Command, input: Option<&str>) -> io::Result<bool> {
    let started = command.stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let mut child = match started {
        Ok(child) => child,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin.write_all(text.as_bytes())?;
    }
    // It leaves a copy of itself behind that holds the clipboard.
    if child.wait()?.success() {
        Ok(true)
    } else {
        Err(io::Error::other("wl-copy failed"))
    }
}

pub fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let group = (0..3).fold(0, |n, i| n << 8 | u32::from(*chunk.get(i).unwrap_or(&0)));
        for i in 0..4 {
            let digit = DIGITS[(group >> (18 - 6 * i)) as usize & 63];
            text.push(if i <= chunk.len() { digit.into() } else { '=' });
        }
    }
    text
}

/// Finds the recipe in a pasted answer, or `None` if there isn't one.
pub fn find_recipe(answer: &str) -> Option<String> {
    // Terminals send pasted lines with a carriage return, and web pages have hard spaces.
    let answer = answer.replace("\r\n", "\n").replace(['\r', '\u{2028}'], "\n").replace('\u{a0}', " ");
    // Some pages hide characters without a width between the lines.
    let answer = answer.replace(['\u{200b}', '\u{feff}'], "");
    let lines: Vec<_> = answer.lines().collect();
    let is_recipe = |lines: &[&str]| lines.iter().any(|l| l.trim() == "[[zones]]");

    let mut recipes = Vec::new();
    let mut fences = lines.iter().enumerate().filter(|(_, l)| l.trim_start().starts_with("```"));
    while let Some((start, _)) = fences.next() {
        let end = fences.next().map_or(lines.len(), |(end, _)| end);
        if is_recipe(&lines[start + 1..end]) {
            recipes.push(lines[start + 1..end].join("\n"));
        }
    }
    // The first one, unless it has a mistake and a later one with as many zones doesn't. One with
    // fewer is only a part of it.
    let zones = |recipe: &str| recipe.lines().filter(|l| l.trim() == "[[zones]]").count();
    let works = |recipe: &String| {
        zones(recipe) >= zones(&recipes[0]) && toml::from_str::<Recipe>(recipe).is_ok()
    };
    if !recipes.is_empty() {
        let best = recipes.iter().position(works).unwrap_or(0);
        return Some(recipes.swap_remove(best));
    }

    // Copied from the page, without the fences: from the first table to the last line of TOML.
    let start = lines.iter().position(|l| ["[output]", "[[zones]]"].contains(&l.trim()))?;
    let end = lines.iter().rposition(|l| is_toml(l))? + 1;
    is_recipe(&lines[start..end]).then(|| lines[start..end].join("\n"))
}

fn is_toml(line: &str) -> bool {
    let line = line.trim();
    let key = line.split_once('=').map_or("", |(key, _)| key.trim_end());
    line.starts_with(['[', ']'])
        || !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The file or folder somebody dropped on the terminal. Each terminal writes its path another way.
pub fn dropped_path(text: &str) -> Option<PathBuf> {
    let line = text.trim().lines().next()?.trim();
    let quoted = ['\'', '"']
        .iter()
        .find_map(|q| line.strip_prefix(*q)?.strip_suffix(*q));
    let path = if let Some(path) = quoted {
        path.replace("'\\''", "'")
    } else if let Some(path) = line.strip_prefix("file://") {
        percent_decoded(path)
    } else if Path::new(line).exists() {
        line.into()
    } else {
        without_backslashes(line)
    };
    let path = match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => path.into(),
    };
    path.exists().then(|| std::path::absolute(&path).unwrap_or(path))
}

fn percent_decoded(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        let code = (*first == b'%')
            .then(|| std::str::from_utf8(tail.get(..2)?).ok())
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        bytes.push(code.unwrap_or(*first));
        rest = if code.is_some() { &tail[2..] } else { tail };
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn without_backslashes(text: &str) -> String {
    let mut chars = text.chars();
    let mut plain = String::new();
    while let Some(c) = chars.next() {
        plain.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECIPE: &str = "[output]\nwidth = 480\n\n[[zones]]\nname = \"sea\"\nshape = { type = \"full\" }";

    #[test]
    fn the_prompt_is_complete() {
        let prompt = prompt();
        assert!(prompt.starts_with("You are"), "{prompt}");
        assert!(prompt.contains("\n[[zones]]\n"));
        assert!(prompt.contains("Do not invent fields"));
        assert!(!prompt.contains("\n>"));

        // The program knows every field in its example, where the tones share a shape.
        let example = find_recipe(&prompt).unwrap();
        let recipe: Recipe = toml::from_str(&example).unwrap();
        assert_eq!(recipe.zones.len(), 4);
        let shapes: Vec<_> = example.lines().filter(|l| l.starts_with("shape")).collect();
        assert!(shapes[0] == shapes[1] && shapes[1] == shapes[2]);

        // A recipe that lost its `[output]` part on the way gets the same settings.
        let without = toml::from_str::<Recipe>(&example[example.find("[[zones]]").unwrap()..]).unwrap();
        assert_eq!(format!("{:?}", without.output), format!("{:?}", recipe.output));

        // The same goes for every pattern and mode in its table.
        let rows: Vec<Vec<_>> = prompt
            .lines()
            .filter(|l| l.starts_with("| ") && l.contains('`') && !l.starts_with("| What"))
            .map(|l| l.split('`').skip(1).step_by(2).collect())
            .collect();
        assert_eq!(rows.len(), 15);
        for row in rows {
            let mode = row.iter().find(|w| ["forward", "sine", "pingpong"].contains(w)).unwrap();
            for pattern in row.iter().filter(|w| *w != mode && **w != "angle_deg") {
                let zone = format!(
                    "[[zones]]\nname = \"x\"\nshape = {{ type = \"full\" }}\npattern = \"{pattern}\"\nmode = \"{mode}\""
                );
                assert!(toml::from_str::<Recipe>(&zone).is_ok(), "{pattern} {mode}");
            }
        }
    }

    #[test]
    fn recipes_are_found_in_answers() {
        let fenced = format!("Sure!\n- the sea\n\n```\nnot this\n```\n```toml\n{RECIPE}\n```\nEnjoy = fun!");
        assert_eq!(find_recipe(&fenced).unwrap(), RECIPE);
        assert_eq!(find_recipe(&fenced.replace('\n', "\r")).unwrap(), RECIPE);
        // Copied from the page, where the fences are gone.
        let rendered = format!("I chose the sea = big.\ntoml\n{RECIPE}\n\nTell me if you want more.");
        assert_eq!(find_recipe(&rendered).unwrap(), RECIPE);
        assert_eq!(find_recipe(&rendered.replace("[output]", "\u{200b}[output]")).unwrap(), RECIPE);
        assert_eq!(find_recipe(RECIPE).unwrap(), RECIPE);
        // A mistake must not cut the rest off, or it would go unnoticed.
        let broken = RECIPE.replace("width = 480", "width = = 480");
        assert_eq!(find_recipe(&broken).unwrap(), broken);
        assert_eq!(find_recipe("I can't see a picture."), None);
        assert_eq!(find_recipe("```toml\n[output]\n```"), None);
        assert_eq!(find_recipe(""), None);
    }

    #[test]
    fn the_first_recipe_that_works_is_used() {
        let zone = &RECIPE[RECIPE.find("[[zones]]").unwrap()..];
        let full = format!("{RECIPE}\n\n{zone}");
        let broken = full.replace("width = 480", "width = = 480");
        let answer = |recipes: &[&str]| {
            let blocks: Vec<_> = recipes.iter().map(|r| format!("Here:\n```toml\n{r}\n```\n")).collect();
            find_recipe(&blocks.join("\n")).unwrap()
        };
        assert_eq!(answer(&[&broken, &full]), full);
        assert_eq!(answer(&[&full, zone]), full);
        assert_eq!(answer(&[&full, &full.replace("480", "640")]), full);
        // The mistake is shown rather than a wallpaper without the other zones.
        assert_eq!(answer(&[&broken, zone]), broken);
        assert_eq!(answer(&[&broken, &broken]), broken);
    }

    #[test]
    fn dropped_paths_are_found() {
        let dir = std::env::temp_dir().join("cyclorama_test_dropped");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("my lake's æ.jpg");
        std::fs::write(&file, "").unwrap();
        let path = file.to_str().unwrap();
        for text in [
            path.to_string(),
            format!("{path}\n"),
            format!("'{}' ", path.replace('\'', "'\\''")),
            path.replace(' ', "\\ ").replace('\'', "\\'"),
            format!("file://{}", path.replace(' ', "%20").replace('æ', "%C3%A6")),
        ] {
            assert_eq!(dropped_path(&text).as_ref(), Some(&file), "{text}");
        }
        assert_eq!(dropped_path(dir.to_str().unwrap()).as_ref(), Some(&dir));
        assert_eq!(dropped_path("/no/such/file.jpg"), None);
        assert_eq!(dropped_path("100% \\"), None);
        assert_eq!(dropped_path(""), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn base64_is_right() {
        for (plain, encoded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg==")] {
            assert_eq!(base64(plain.as_bytes()), encoded);
        }
    }
}
