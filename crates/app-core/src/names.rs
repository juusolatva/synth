//! Default names for new things: "Track 3", "Pattern 2", "Reverb 1".

/// The first "{prefix} N" that `used` does not contain, counting from 1.
pub(crate) fn first_unused_name<'a>(prefix: &str, used: impl Iterator<Item = &'a str>) -> String {
    let used: Vec<&str> = used.collect();
    (1..)
        .map(|n| format!("{prefix} {n}"))
        .find(|name| !used.contains(&name.as_str()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::first_unused_name;

    #[test]
    fn takes_the_lowest_free_number() {
        assert_eq!(first_unused_name("Reverb", [].into_iter()), "Reverb 1");
        let used = ["Reverb 1", "Reverb 3", "Delay 2"];
        assert_eq!(first_unused_name("Reverb", used.into_iter()), "Reverb 2");
        assert_eq!(first_unused_name("Delay", used.into_iter()), "Delay 1");
    }
}
