//! Why a command could not be read for certain, in words an agent can act on: what Autopilot
//! tells it when it declines the command (autopilot_answers.rs).

/// One reason. The order is the order they are told in: the most particular first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum Unread {
    /// A quote, a `$(`, a `${` or a backtick left open.
    Open,
    /// A function defined in the command line.
    Function,
    /// `eval`, `trap`, `watch`, `env -S`: text run from words. And the builtins the grammar
    /// leaves out: `source`, `exec`, `builtin`, `command`, `alias`, `shopt`, `set`, `read`.
    Eval,
    /// Text a shell or an interpreter is handed from a pipe, a file, or a heredoc the shell
    /// fills in.
    Shell,
    /// The program is a variable or a substitution.
    Program,
    /// A git command, option or value that is a variable, or not one the rules know.
    Git,
    /// The same for gh.
    Gh,
    /// A web or GitHub API call that is not plainly a read.
    Web,
    /// A file written or deleted through a variable, a substitution or `~name`.
    Path,
    /// An option the rules do not know, or a word the shell fills in, on a program that runs
    /// another or writes files.
    Option,
    /// An `awk`, `sed` or `perl` script that is more than prints and substitutions.
    Script,
    /// `xargs` handing words to a program that can change things.
    Xargs,
    /// A protected place given to a program the rules do not know.
    Protected,
    /// A link made and something written or deleted in the same line.
    Link,
    /// A file written and run in the same line.
    Staged,
    /// `if`, a loop that is not the plain `for`, `case`, `[[` (grammar.rs).
    Block,
    /// `( … )`, `{ …; }`, `!` before a command.
    Group,
    /// A backtick, `<(…)`, `$(…)` nested too deep.
    Substitution,
    /// A here-string, a heredoc the shell fills in or that feeds a shell or an interpreter.
    Heredoc,
    /// `${NAME…}`, `$((…))`, `$'…'`, a list, `{a,b}`.
    Expansion,
    /// A redirect that is not one of the plain ones.
    Redirect,
    /// A comment, a control character, a line carried on inside a word.
    Text,
    /// A program that runs another, or one the rules do not know where that is asked.
    Runner,
    /// Ghostex's own CLI asked to type into a terminal, or to start or steer a session.
    Ghostex,
    /// A name the shell itself reads set in the text (`HOME=`, `PATH=`, `GIT_DIR=`).
    Setting,
    /// Too long, too nested, or a loop over too many words.
    Long,
    /// Anything else.
    Other,
}

impl Unread {
    const ALL: [Self; 27] = [
        Self::Open,
        Self::Function,
        Self::Eval,
        Self::Shell,
        Self::Program,
        Self::Git,
        Self::Gh,
        Self::Web,
        Self::Path,
        Self::Option,
        Self::Script,
        Self::Xargs,
        Self::Protected,
        Self::Link,
        Self::Staged,
        Self::Block,
        Self::Group,
        Self::Substitution,
        Self::Heredoc,
        Self::Expansion,
        Self::Redirect,
        Self::Text,
        Self::Runner,
        Self::Ghostex,
        Self::Setting,
        Self::Long,
        Self::Other,
    ];

    /// What could not be read, to finish "I couldn't read it for certain: ".
    pub(in crate::server) fn saw(self) -> &'static str {
        match self {
            Self::Open => "a quote, a $( or a ${ is left open",
            Self::Function => "it defines a shell function",
            Self::Eval => "it uses eval, source, exec, alias, set, read, printf -v, declare with an option other than -x, -r or -g, or another builtin that changes what the words after it run",
            Self::Shell => "it hands text to a shell or an interpreter through a pipe, a file or a heredoc that holds a variable, uses a shell in a form other than bash -c '…' or bash file.sh with plain options (ksh, csh, fish and PowerShell in any form), or gives a program I have no rule for something to read",
            Self::Program => "the program it runs is a variable or a substitution",
            Self::Git => "a git command, option or value is a variable, a substitution or not one I know, or it applies a patch whose files the command does not name",
            Self::Gh => "a gh command, option or value is a variable, a substitution or not one I know",
            Self::Web => "a web or GitHub API call is not plainly a read of one address",
            Self::Path => "a file it writes or deletes is named through a variable, a substitution, a wildcard (* ? [ ]) or ~name, follows a cd to a folder the command does not name, or is a folder's whole contents or an archive's whose names the command does not show",
            Self::Option => "a command that runs another or writes files has an option I don't know, or a word the shell fills in",
            Self::Script => "an awk, sed or perl script does more than print or substitute, or holds a variable",
            Self::Xargs => "xargs hands words to a program that can change things",
            Self::Protected => "it gives a protected place (keys, shell startup files, git's own files, agent or Ghostex settings) to a program I have no rule for",
            Self::Link => "it makes a link and writes or deletes in the same line",
            Self::Staged => "it writes a file and runs that file in the same command, so what runs was only text when I read it",
            Self::Block => "it uses an if, a case, [[ ]] or a loop other than a plain for over written-out words, or a for with a pipe or a redirect on it, or one inside another",
            Self::Group => "it groups commands in ( ) or { }, or puts ! before one",
            Self::Substitution => "it holds a backtick, a <( ) or a $( ) nested too deep",
            Self::Heredoc => "it uses a here-string or a heredoc that the shell fills in, hands a heredoc to a shell or to a program I have no rule for, or (on a Mac) has one inside $( ) with a quote, a bracket, a #, a backslash or a $ in its text",
            Self::Expansion => "it uses ${NAME} with more than the name in it, $(( )), $'…', a list, braces such as {a,b}, or a value that holds a [ with a $( ) in it",
            Self::Redirect => "it uses a redirect other than >, >>, <, 2>, &> and 2>&1",
            Self::Text => "it holds a comment, a control character or a line carried on with a backslash at its end",
            Self::Runner => "it runs a command through a program that runs another (a database's own program among them), or one I have no rule for",
            Self::Ghostex => "it asks ghostex to type into a terminal, to start or steer a session, or for something I have no rule for",
            Self::Setting => "it sets a name the shell, git or a tool reads for itself (HOME, PATH, IFS, TMPDIR, OPTIND, GIT_…, GH_…, CARGO_…, PYTHON…, NODE_…), or one that is not written out",
            Self::Long => "it is too long, too nested or loops over too many words",
            Self::Other => "part of it is not plain commands and words",
        }
    }

    /// What to write instead.
    pub(in crate::server) fn fix(self) -> &'static str {
        match self {
            Self::Open => "Close it.",
            Self::Function => "Write the commands out without a function.",
            Self::Eval => "Write the commands out plainly, and run a file's commands by naming the file to a program.",
            Self::Shell => "Write the commands out in the command itself with every value written out; with a shell, use bash -c '…' or bash file.sh and nothing before it but -e, -u, -x, -l or -o pipefail; name the file a program reads.",
            Self::Program => "Write the program's name or path out.",
            Self::Git => "Write the git command out with its branch, commit or file written out instead of the variable, and make a patch's changes with edits.",
            Self::Gh => "Write the gh command out with its number, name or address written out instead of the variable.",
            Self::Web => "Use one address written out and plain options, with no variable where the address, the method or the data is.",
            Self::Path => "Write the whole path of each file out.",
            Self::Option => "Use its common options, and put -- before a word that starts with a variable or a *.",
            Self::Script => "Use a plain script with the values written out, or change the file with an edit.",
            Self::Xargs => "Run that program with its words written out.",
            Self::Protected => "Read it with cat, grep or ls; a change there is the user's to make.",
            Self::Link => "Make the link in a command of its own.",
            Self::Staged => "Write the file first, in a command of its own or with an edit, and run it in the next command.",
            Self::Block => "Run the commands one after another, joined with && or ; where needed, and write a loop's output to a file inside the loop.",
            Self::Group => "Write the commands out one after another.",
            Self::Substitution => "Use $( ) around one plain command, or run the inner command first.",
            Self::Heredoc => "Quote the heredoc's delimiter (<<'EOF') and hand it to a program that only reads text (git commit -F - <<'EOF') or to python3, node or another interpreter (python3 - <<'EOF'), or put the text or the script in a file and name the file.",
            Self::Expansion => "Write the value out.",
            Self::Redirect => "Use one of those.",
            Self::Text => "Leave the comment out and write each command on one line.",
            Self::Runner => "Run the inner command by itself.",
            Self::Ghostex => "Hand work on with ghostex agents send or ghostex coordinator, read with the ghostex read verbs, or leave this one for the user.",
            Self::Setting => "Leave it as it is.",
            Self::Long => "Split it into shorter commands.",
            Self::Other => "Write it as plain commands with every value written out.",
        }
    }
}

/// The reasons one command could not be read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::server) struct Unreads {
    reasons: u32,
    /// A `source`, a `.` or an `eval` stands before a variable: none after it is known.
    sourced: bool,
    /// A variable is set after an `&&` or an `||` and used after that chain ends.
    chained: bool,
}

impl Unreads {
    pub(in crate::server) fn add(&mut self, why: Unread) {
        self.reasons |= 1 << why as u32;
    }

    pub(in crate::server) fn join(&mut self, other: Self) {
        self.reasons |= other.reasons;
        self.sourced |= other.sourced;
        self.chained |= other.chained;
    }

    pub(in crate::server) fn sourced(&mut self) {
        self.sourced = true;
    }

    pub(in crate::server) fn chained(&mut self) {
        self.chained = true;
    }

    pub(in crate::server) fn is_empty(self) -> bool {
        self.reasons == 0
    }

    /// Whether these are all the reasons there are. `false` without any reason.
    pub(in crate::server) fn only(self, these: &[Unread]) -> bool {
        let these = these.iter().fold(0, |all, why| all | 1 << *why as u32);
        self.reasons != 0 && self.reasons & !these == 0 && !self.sourced && !self.chained
    }

    /// The reasons, the most particular first. `Other` stands alone only.
    pub(in crate::server) fn list(self) -> Vec<Unread> {
        let all: Vec<Unread> = Unread::ALL
            .into_iter()
            .filter(|why| self.reasons & (1 << *why as u32) != 0)
            .collect();
        let particular: Vec<Unread> = all
            .iter()
            .copied()
            .filter(|why| *why != Unread::Other)
            .collect();
        match (particular.is_empty(), all.is_empty()) {
            (false, _) => particular,
            (true, false) => all,
            (true, true) => vec![Unread::Other],
        }
    }

    /// What the agent is told: what could not be read and what to write instead, for the first
    /// two reasons.
    pub(in crate::server) fn told(self) -> String {
        let list = self.list();
        let told: Vec<String> = list
            .iter()
            .take(2)
            .map(|why| format!("{}. {}", why.saw(), why.fix()))
            .collect();
        let variable = list.iter().any(|why| {
            matches!(
                why,
                Unread::Program | Unread::Git | Unread::Gh | Unread::Web | Unread::Path
            )
        });
        let mut text = told.join(" Also: ");
        if let Some(first) = text.chars().next() {
            text.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
        }
        if self.sourced && variable {
            text.push_str(" A source, a . or an eval earlier in the line makes every variable after it unknown: run it in a command of its own, or write the values out.");
        }
        if self.chained && variable {
            text.push_str(" A variable set after an && may not be set when the command before it fails: set it at the start of the line, or after a ; instead.");
        }
        text
    }

    /// The same for the user's log, short.
    pub(in crate::server) fn noted(self) -> &'static str {
        self.list()
            .first()
            .map_or(Unread::Other.saw(), |why| why.saw())
    }
}
