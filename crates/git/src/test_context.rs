//! Only treat a standard trailing Rust test module as test code.

/// Return the zero-based attribute line. Keep normal review for unusual formatting,
/// nested or external modules and production code after tests.
pub fn test_start(path: &str, text: &str) -> Option<usize> {
    if !path.ends_with(".rs") || !text.contains("#[cfg(test)]") {
        return None;
    }
    let mut lines = text
        .lines()
        .rev()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty() && !line.trim_start().starts_with("//"));
    let (_, end) = lines.next()?;
    if end.trim_end() != "}" {
        return None;
    }
    // Use rustfmt indentation to find the module without counting braces in strings.
    let (_, declaration) = lines.find(|(_, line)| !line.starts_with(char::is_whitespace))?;
    let name = declaration
        .trim_end()
        .strip_prefix("mod ")?
        .strip_suffix('{')?
        .trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let (line, attribute) = lines.next()?;
    (attribute.trim_end() == "#[cfg(test)]").then(|| text.lines().count() - line - 1)
}

#[cfg(test)]
mod tests {
    use super::test_start;

    #[test]
    fn finds_trailing_test_modules_with_braces_in_strings() {
        let sample = "fn main() {}\r\n\r\n#[cfg(test)]\r\n// separate\r\nmod checks {\r\n    fn case() { log(\"}\"); }\r\n}\r\n";
        assert_eq!(test_start("src/main.rs", sample), Some(2));
        assert_eq!(test_start("src/main.js", sample), None);
    }

    #[test]
    fn declines_uncertain_scopes() {
        for sample in [
            "#[cfg(test)]\nmod tests;\n",
            "#[cfg(test)]\nmod tests {\n}\nfn production() {\n}\n",
            "#[cfg(test)]\nfn test_only() {\n}\n",
            "mod test_helpers {\n}\n",
            "// #[cfg(test)]\nmod tests {\n}\n",
            "#[cfg(test)]\nmod tests {\n    fn sample() {}\n",
            "mod production {\n    #[cfg(test)]\n    mod tests {\n    }\n}\n",
        ] {
            assert_eq!(test_start("lib.rs", sample), None, "{sample}");
        }
    }
}
