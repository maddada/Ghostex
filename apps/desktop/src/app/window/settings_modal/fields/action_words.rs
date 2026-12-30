//! What installing, updating, reinstalling or uninstalling a tool says, as whole sentences, so each
//! language puts the tool's name where it belongs.
use ghostex_i18n::tr_args;

/// "Installing Claude Swap…"
pub(crate) fn running_words(action: &str, name: &str) -> String {
    let named = [("name", name)];
    match action {
        "install" => tr_args("Installing {name}…", &named),
        "update" => tr_args("Updating {name}…", &named),
        "reinstall" => tr_args("Reinstalling {name}…", &named),
        _ => tr_args("Uninstalling {name}…", &named),
    }
}

/// "Claude Swap installed"
pub(crate) fn done_words(action: &str, name: &str) -> String {
    let named = [("name", name)];
    match action {
        "install" => tr_args("{name} installed", &named),
        "update" => tr_args("{name} updated", &named),
        "reinstall" => tr_args("{name} reinstalled", &named),
        _ => tr_args("{name} uninstalled", &named),
    }
}

/// "Claude Swap install failed"
pub(crate) fn failed_words(action: &str, name: &str) -> String {
    let named = [("name", name)];
    match action {
        "install" => tr_args("{name} install failed", &named),
        "update" => tr_args("{name} update failed", &named),
        "reinstall" => tr_args("{name} reinstall failed", &named),
        _ => tr_args("{name} uninstall failed", &named),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_english_sentences() {
        assert_eq!(running_words("update", "Hex"), "Updating Hex…");
        assert_eq!(done_words("install", "Hex"), "Hex installed");
        assert_eq!(failed_words("uninstall", "Hex"), "Hex uninstall failed");
    }
}
