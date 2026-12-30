//! Names in a sentence, joined as the app's language joins them.

/// "Work", "Work and Personal", "Work, Personal and Agency". The names stay as they are.
pub(crate) fn and_list<S: AsRef<str>>(names: &[S]) -> String {
    match names {
        [] => String::new(),
        [one] => one.as_ref().to_string(),
        [first @ .., last] => ghostex_i18n::tr_args(
            "{names} and {last}",
            &[
                (
                    "names",
                    &first
                        .iter()
                        .map(|name| name.as_ref())
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
                ("last", last.as_ref()),
            ],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::and_list;

    #[test]
    fn names_are_joined_with_one_and() {
        assert_eq!(and_list::<&str>(&[]), "");
        assert_eq!(and_list(&["Work"]), "Work");
        assert_eq!(and_list(&["Work", "Personal"]), "Work and Personal");
        assert_eq!(
            and_list(&["Work", "Personal", "Agency"]),
            "Work, Personal and Agency"
        );
    }
}
