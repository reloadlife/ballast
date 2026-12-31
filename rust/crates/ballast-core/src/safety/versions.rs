//! Folders named for an app version ("PyCharm2024.2"), as JetBrains IDEs and
//! Android Studio keep one per version.

use crate::paths;

/// "PyCharm2024.2" → ("pycharm", [2024, 2]); "2.1.353" → ("", [2, 1, 353]).
fn parse(name: &str) -> Option<(String, Vec<u64>)> {
    let digit = name.find(|c: char| c.is_ascii_digit())?;
    let (product, version) = name.split_at(digit);
    let version: Option<Vec<u64>> = version.split('.').map(|n| n.parse().ok()).collect();
    let version = version.filter(|v| v.len() >= 2)?;
    product.chars().all(char::is_alphabetic).then(|| (product.to_lowercase(), version))
}

/// The newest folder among `siblings` for the same product as `name` and a
/// newer version, if there is one.
pub fn newer<'a>(name: &str, siblings: &'a [String]) -> Option<&'a str> {
    let (product, version) = parse(name)?;
    let newest = siblings
        .iter()
        .filter_map(|sibling| parse(sibling).map(|(p, v)| (p, v, sibling)))
        .filter(|(p, v, _)| *p == product && *v > version)
        .max_by(|a, b| a.1.cmp(&b.1));
    newest.map(|(_, _, sibling)| sibling.as_str())
}

/// A newer version's folder beside the folder at `path`, read from disk.
pub fn newer_sibling(path: &str) -> Option<String> {
    newer(paths::name(path), &paths::names_in(paths::parent(path)?)).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_of_one_product() {
        let siblings =
            ["PyCharm2024.2", "PyCharm2025.1", "GoLand2026.1", "PyCharmCE2026.1", "consentOptions"].map(String::from);
        assert_eq!(newer("PyCharm2024.2", &siblings), Some("PyCharm2025.1"));
        assert_eq!(newer("PyCharm2025.1", &siblings), None);
        assert_eq!(newer("PyCharm2025.1.1", &siblings), None);
        assert_eq!(newer("consentOptions", &siblings), None);
        assert_eq!(newer("PyCharm2023", &siblings), None);
        assert_eq!(newer("2.1.9", &["2.1.10".to_owned()]), Some("2.1.10"));
    }
}
