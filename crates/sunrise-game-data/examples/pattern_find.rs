//! The Rust side of tools/pattern_fuzz.py: `pattern_find FILE` prints, for each line of the file, what
//! `tools/pattern_fuzz/PatternFuzz.java` prints for it.
use std::io::{BufRead, Write};
use sunrise_game_data::pattern::Pattern;

fn main() -> std::io::Result<()> {
    let file = std::env::args().nth(1).expect("pattern_find FILE");
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for line in std::io::BufReader::new(std::fs::File::open(file)?).lines() {
        let line = line?;
        let mut names = line.split('\u{1}');
        let found = match Pattern::new(names.next().unwrap_or_default()) {
            None => "E".to_owned(),
            Some(pattern) => names
                .map(|name| if pattern.is_match(name) { '1' } else { '0' })
                .collect(),
        };
        writeln!(out, "{found}")?;
    }
    Ok(())
}
