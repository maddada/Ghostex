use super::*;

#[test]
fn a_refused_password_says_why() {
    assert!(matches!(
        password_refusal(1, "Sorry, try again.\nsudo: no password was provided\nsudo: 1 incorrect password attempt\n"),
        SudoOutcome::WrongPassword
    ));
    assert!(matches!(
        password_refusal(1, "sudo: Authentication failed, try again.\n"),
        SudoOutcome::WrongPassword
    ));
    assert!(matches!(
        password_refusal(1, "sam is not in the sudoers file.\n"),
        SudoOutcome::Refused(_)
    ));
    assert!(matches!(
        password_refusal(1, "The account is locked due to 3 failed logins.\n"),
        SudoOutcome::Refused(_)
    ));
    assert!(matches!(
        password_refusal(1, "sudo: sorry, you must have a tty to run sudo\n"),
        SudoOutcome::NeedsTerminal
    ));
    assert!(matches!(
        password_refusal(-1, ""),
        SudoOutcome::NeedsTerminal
    ));
}

#[test]
fn only_sudos_own_lines_count_as_a_refusal() {
    assert!(sudo_refused(1, "sudo: a password is required\n"));
    assert!(sudo_refused(
        1,
        "sudo: interactive authentication is required\n"
    ));
    // The package manager ran and failed: never run again with the password.
    assert!(!sudo_refused(
        1,
        "loading packages...\nerror: failed to commit transaction\n"
    ));
    assert!(!sudo_refused(1, ""));
    assert!(!sudo_refused(0, "sudo: something\n"));
}
