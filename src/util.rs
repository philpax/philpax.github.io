use std::path::{Component, Path, PathBuf};

pub use paxsite_content::slugify;

/// Normalizes a path by resolving `..` and `.` components.
pub fn normalize_path(path: &Path) -> PathBuf {
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                components.pop();
            }
            Component::CurDir => {}
            c => components.push(c),
        }
    }
    components.iter().collect()
}

pub fn pluralize(s: &str, count: usize) -> String {
    if count == 1 {
        s.to_string()
    } else {
        format!("{s}s")
    }
}

// massively inefficient but who cares
pub fn number_to_comma_separated_string(number: usize) -> String {
    if number == 0 {
        return "0".to_string();
    }
    let mut temp = vec![];
    let mut number = number;
    while number > 0 {
        temp.push(number % 1000);
        number /= 1000;
    }
    temp.reverse();
    let mut output = String::new();
    for (i, n) in temp.iter().enumerate() {
        if i > 0 {
            output.push(',');
            output.push_str(&format!("{n:03}"));
        } else {
            output.push_str(&n.to_string());
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_normalized() {
        assert_eq!(
            normalize_path(Path::new("a/b/../c/d.md")),
            PathBuf::from("a/c/d.md")
        );
        assert_eq!(
            normalize_path(Path::new("a/./b/c.md")),
            PathBuf::from("a/b/c.md")
        );
        assert_eq!(
            normalize_path(Path::new("a/b/c/../../d.md")),
            PathBuf::from("a/d.md")
        );
    }
}
