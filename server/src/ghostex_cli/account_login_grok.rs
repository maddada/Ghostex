//! `ghostex account-login grok`: signs in to a Grok Build account in a folder of its own and keeps
//! it as an account of Settings > Accounts (accounts/grok_homes.rs). Grok Build does the signing in
//! and writes the sign-in itself; this only picks the folder and checks who it was.
//! SEE-ALSO: accounts/setup.rs starts it and reads its result file.
use super::account_login::LoginFailure;
use crate::accounts::{grok_homes::Homes, helpers, usage_only::grok};
use serde_json::{json, Value};
use std::path::Path;

pub(super) const HELP: &str = "Usage: ghostex account-login grok [--account NUMBER] [--email EMAIL] [--device-auth] [--json] [--result-file PATH]\n\nSign in to a Grok Build account and keep it beside this computer's own Grok sign-in.\nWithout --account, saves the account you choose in the browser; --email requires that account.\nWith --account, signs in again to that account only.\n--device-auth signs in with a one-time code on another device.\n--result-file writes the saved account, or the reason the login failed, to PATH as JSON.";

/// The saved identity of the account a Reconnect in Settings signs in to again.
pub(crate) const SAVED_IDENTITY_ENV: &str = "GHOSTEX_GROK_LOGIN_IDENTITY";

#[derive(Debug, Default, PartialEq)]
struct Asked {
    account: Option<String>,
    email: Option<String>,
    device: bool,
    json: bool,
}

fn asked(args: &[String]) -> Option<Asked> {
    let mut asked = Asked::default();
    let mut args = args.iter();
    if args.next().map(String::as_str) != Some("grok") {
        return None;
    }
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => asked.json = true,
            "--device-auth" => asked.device = true,
            "--account" => {
                let number = args.next()?;
                number.parse::<u32>().ok().filter(|number| *number > 0)?;
                asked.account = Some(number.clone());
            }
            "--email" => asked.email = Some(args.next()?.trim().to_string()),
            _ => return None,
        }
    }
    Some(asked)
}

/// The saved account as `{"schemaVersion":1,"account":{"number","email"}}`, or `None` for `--help`.
pub(super) fn login(args: &[String]) -> Result<Option<Value>, LoginFailure> {
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "--help" | "-h"))
    {
        println!("{HELP}");
        return Ok(None);
    }
    let asked = asked(args).ok_or_else(|| LoginFailure::plain(HELP))?;
    let homes = Homes::here();
    if let Some(number) = &asked.account {
        if homes.folder(number).is_none() {
            return Err(LoginFailure::plain(
                "This account is no longer on this computer. Add it again.",
            ));
        }
    }
    let grok_cli = helpers::executable(&crate::resume_lookup::home_dir(), "grok")
        .ok_or_else(|| LoginFailure::plain("Install Grok Build first."))?;
    let folder = homes.prepare_new().map_err(|error| {
        LoginFailure::plain(format!("Couldn't make this account's folder: {error}"))
    })?;
    let saved = sign_in(&grok_cli, &homes, &folder, &asked);
    if saved.is_err() {
        homes.drop_new(&folder);
    }
    let saved = saved?;
    if asked.json {
        println!("{saved}");
    } else {
        println!(
            "Saved Grok account {}: {}",
            saved["account"]["number"],
            saved["account"]["email"].as_str().unwrap_or_default()
        );
    }
    Ok(Some(saved))
}

fn sign_in(
    grok_cli: &Path,
    homes: &Homes,
    folder: &Path,
    asked: &Asked,
) -> Result<Value, LoginFailure> {
    println!("Choose the Grok account in the browser.");
    let mut command = std::process::Command::new(grok_cli);
    command.arg("login").env("GROK_HOME", folder);
    if asked.device {
        command.arg("--device-auth");
    }
    let status = command
        .status()
        .map_err(|error| LoginFailure::plain(format!("Couldn't start Grok Build: {error}")))?;
    let person = grok::person_in(folder);
    if !status.success() || person.is_none() {
        return Err(LoginFailure::plain(
            "Grok Build did not finish signing in. Try again.",
        ));
    }
    let email = person.map(|person| person.email).unwrap_or_default();
    if let Some(wanted) = &asked.email {
        if !email.eq_ignore_ascii_case(wanted) {
            return Err(LoginFailure::plain(format!(
                "The browser signed in to {email} instead of {wanted}. Try again and choose the requested account. No saved account was changed."
            )));
        }
    }
    let saved = std::env::var(SAVED_IDENTITY_ENV)
        .ok()
        .filter(|identity| !identity.is_empty());
    let number = homes
        .keep(folder, asked.account.as_deref(), saved.as_deref())
        .map_err(LoginFailure::plain)?;
    let number = number
        .parse::<u64>()
        .map_err(|_| LoginFailure::plain("The saved account has no number."))?;
    Ok(json!({ "schemaVersion": 1, "account": { "number": number, "email": email } }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Option<Asked> {
        asked(&text.split(' ').map(str::to_string).collect::<Vec<_>>())
    }

    #[test]
    fn arguments_are_read_and_unknown_ones_refused() {
        assert_eq!(read("grok"), Some(Asked::default()));
        let again = read("grok --json --account 2 --device-auth").unwrap();
        assert_eq!(again.account.as_deref(), Some("2"));
        assert!(again.device && again.json);
        for refused in [
            "claude",
            "grok --account",
            "grok --account 0",
            "grok --account ../x",
            "grok --other",
        ] {
            assert_eq!(read(refused), None, "{refused}");
        }
    }
}
