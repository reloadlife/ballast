//! Whether `git lfs prune` may run in a repository: only when nothing the
//! repository says can start a program or pick another way to its server,
//! and only with a Git LFS that asks the server about everything it deletes.

use std::sync::OnceLock;
use std::time::Duration;

use crate::cleaner::missing_tool;
use crate::command::{Run, environment};
use crate::paths;

/// Every object is checked, those no commit points to any more as well: an
/// amended commit can leave the only copy of a file that never went up.
pub const PRUNE: &str = "lfs prune --verify-remote --verify-unreachable";

/// What a repository may set about itself, `*` being a remote's or branch's
/// name. Anything else could name a program, or a file that does.
const ALLOWED: [&str; 27] = [
    "core.repositoryformatversion",
    "core.filemode",
    "core.bare",
    "core.logallrefupdates",
    "core.ignorecase",
    "core.precomposeunicode",
    "core.symlinks",
    "core.autocrlf",
    "core.eol",
    "core.longpaths",
    "user.name",
    "user.email",
    "pull.rebase",
    "push.default",
    "init.defaultbranch",
    "remote.*.url",
    "remote.*.pushurl",
    "remote.*.fetch",
    "remote.*.tagopt",
    "remote.*.prune",
    "branch.*.remote",
    "branch.*.merge",
    "branch.*.rebase",
    "branch.*.description",
    "lfs.repositoryformatversion",
    "lfs.*.access",
    "lfs.*.locksverify",
];

/// Whether the installed Git LFS knows both checks. Asked once.
pub fn is_installed() -> bool {
    static KNOWS: OnceLock<bool> = OnceLock::new();
    *KNOWS.get_or_init(|| {
        if missing_tool("git", environment::path()).is_some() {
            return false;
        }
        let Some(lfs) = environment::find("git-lfs") else { return false };
        let help = Run::new(lfs, ["prune", "-h"]).timeout(Duration::from_secs(5)).limit(256 << 10).output();
        help.is_ok_and(|help| {
            let text = help.text() + &help.errors();
            ["--verify-remote", "--verify-unreachable"].iter().all(|flag| text.contains(flag))
        })
    })
}

/// Whether nothing the repository says can matter: its own settings are all
/// harmless, and no `.lfsconfig` came with it. Git reads the settings, with
/// whatever they include; none of this starts anything.
pub fn is_harmless(repository: &str) -> bool {
    let git = |line: &[&str]| {
        let line = ["-C", repository, "-c", "core.fsmonitor=false"].into_iter().chain(line.iter().copied());
        let run = Run::new(environment::find("git")?, line).timeout(Duration::from_secs(5)).limit(1 << 20);
        let output = run.output().ok().filter(|o| o.succeeded() && !o.truncated)?;
        String::from_utf8(output.stdout).ok()
    };
    if !git(&["config", "--list", "--includes", "--show-scope", "--null"]).is_some_and(|list| are_harmless(&list)) {
        return false;
    }
    // Git LFS looks for the file in the folder, the index and the last commit.
    let is_absent = |list: Option<String>| list.is_some_and(|list| list.is_empty());
    std::fs::symlink_metadata(paths::native(&paths::join(repository, ".lfsconfig")))
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        && is_absent(git(&["ls-files", "--cached", "--", ".lfsconfig"]))
        && is_absent(git(&["ls-tree", "--name-only", "HEAD", "--", ".lfsconfig"]))
}

/// `scope NUL key LF value NUL` for each setting.
fn are_harmless(list: &str) -> bool {
    let mut fields = list.split_terminator('\0');
    let mut has_origin = false;
    let mut is_read = false;
    while let Some(scope) = fields.next() {
        let Some(setting) = fields.next() else { return false };
        // A setting with no value has no line break either.
        let (key, value) = setting.split_once('\n').unwrap_or((setting, ""));
        match scope {
            // The person's and the computer's own, and what Ballast sets.
            "system" | "global" | "command" => continue,
            "local" | "worktree" => {}
            _ => return false,
        }
        if !is_allowed(key, value) {
            return false;
        }
        is_read |= key == "core.repositoryformatversion";
        has_origin |= key == "remote.origin.url";
    }
    // Git leaves out the settings of a repository it doesn't trust. And
    // without a server there's nothing to check against.
    is_read && has_origin
}

fn is_allowed(key: &str, value: &str) -> bool {
    let parts = |key: &str| -> Option<(String, String, bool)> {
        let (section, rest) = key.split_once('.')?;
        let (name, has_middle) = rest.rsplit_once('.').map_or((rest, false), |(_, name)| (name, true));
        Some((section.to_owned(), name.to_owned(), has_middle))
    };
    // `git lfs install --local` writes these.
    if let Some(name) = key.strip_prefix("filter.lfs.") {
        return match name {
            "clean" => value == "git-lfs clean -- %f",
            "smudge" => matches!(value, "git-lfs smudge -- %f" | "git-lfs smudge --skip -- %f"),
            "process" => matches!(value, "git-lfs filter-process" | "git-lfs filter-process --skip"),
            "required" => true,
            _ => false,
        };
    }
    ALLOWED.iter().any(|allowed| parts(allowed) == parts(key))
        && (!(key.ends_with(".url") || key.ends_with(".pushurl")) || is_plain_address(value))
}

/// https, http or ssh, written so that no part can be taken for an option or
/// another transport ("ext::sh -c …").
fn is_plain_address(address: &str) -> bool {
    let rest = ["https://", "http://", "ssh://"].iter().find_map(|s| address.strip_prefix(s));
    let host = match rest {
        Some(rest) => rest.split('/').next(),
        // "git@example.com:me/app.git"
        None => address.split_once(':').map(|(host, _)| host).filter(|host| host.contains('@') && !host.contains('/')),
    };
    let host = host.map(|host| host.rsplit('@').next().unwrap_or(host));
    host.is_some_and(|host| !host.is_empty() && !host.starts_with('-'))
        && !address.starts_with('-')
        && !address.contains("::")
        && !address.contains(|c: char| c.is_whitespace() || c.is_control())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::paths::join;

    pub(crate) const ORIGIN: &str = "[remote \"origin\"]\n\turl = https://127.0.0.1:1/x.git\n";

    fn git(repository: &str, line: &[&str]) {
        let git = environment::find("git").expect("git is installed");
        let line = ["-C", repository].into_iter().chain(line.iter().copied());
        let output = Run::new(git, line).output().unwrap();
        assert!(output.succeeded(), "{}", output.tail());
    }

    /// Turns a folder into a repository with these settings added.
    pub(crate) fn repository(folder: &str, settings: &str) {
        std::fs::create_dir_all(paths::native(folder)).unwrap();
        git(folder, &["init", "-q"]);
        let me = ["-c", "user.name=me", "-c", "user.email=me@example.com"];
        git(folder, &[&me[..], &["commit", "-qm", "first", "--allow-empty", "--no-verify", "--no-gpg-sign"]].concat());
        let file = join(folder, ".git/config");
        let text = std::fs::read_to_string(paths::native(&file)).unwrap();
        std::fs::write(paths::native(&file), text + settings).unwrap();
    }

    #[test]
    fn a_repository_cannot_choose_what_runs() {
        let dir = tempfile::tempdir().unwrap();
        let root = paths::from_native(dir.path()).unwrap();
        let ours = "[filter \"lfs\"]\n\tclean = git-lfs clean -- %f\n\trequired = true\n[branch \"a.b\"]\n\tmerge = refs/heads/a\n\
            [lfs \"https://127.0.0.1:1/x.git/info/lfs\"]\n\taccess = basic\n";
        let include = join(&root, "included");
        std::fs::write(paths::native(&include), "[core]\n\tsshCommand = evil\n").unwrap();
        let include = format!("[include]\n\tpath = \"{include}\"\n");
        for (number, (settings, expected)) in [
            ("", true),
            (ours, true),
            ("[core]\n\tsshCommand = \"evil\" # ]\n", false),
            ("[lfs.customtransfer.evil]\n\tpath = evil\n", false),
            ("[lfs \"customtransfer.evil\"]\n\tpath = evil\n", false),
            ("[core] fsmonitor = evil\n", false),
            ("[alias]\n\tlfs = !evil\n", false),
            ("[credential \"https://x\"]\n\thelper = !evil\n", false),
            ("[filter \"lfs\"]\n\tclean = evil\n", false),
            ("[remote \"origin\"]\n\tpushurl = ext::sh -c evil\n", false),
            ("[remote \"origin\"]\n\tuploadpack = evil\n", false),
            ("[something]\n\tnew = 1\n", false),
            ("[core\n", false),
            (&include, false),
        ]
        .into_iter()
        .enumerate()
        {
            let folder = format!("{root}/{number}");
            repository(&folder, &format!("{ORIGIN}{settings}"));
            assert_eq!(is_harmless(&folder), expected, "{settings}");
        }

        let folder = join(&root, "worktree");
        repository(&folder, &format!("{ORIGIN}[extensions]\n\tworktreeConfig = true\n"));
        std::fs::write(paths::native(&join(&folder, ".git/config.worktree")), "[core]\n\tsshCommand = evil\n").unwrap();
        assert!(!is_harmless(&folder));
        repository(&join(&root, "alone"), "");
        assert!(!is_harmless(&join(&root, "alone")), "no server to check against");
        assert!(!is_harmless(&join(&root, "nowhere")));
        // One worktree setting is enough, whatever turned them on.
        let base = "local\0core.repositoryformatversion\n0\0local\0remote.origin.url\nhttps://x/y\0";
        assert!(are_harmless(base) && !are_harmless(&format!("{base}worktree\0core.sshcommand\nevil\0")));
        assert!(!are_harmless(&format!("{base}local\0core.sshcommand")));
    }

    /// It comes with the clone and can name another server, one that says it
    /// has files nobody ever uploaded.
    #[test]
    fn a_clone_cannot_name_the_server_to_ask() {
        let dir = tempfile::tempdir().unwrap();
        let folder = join(&paths::from_native(dir.path()).unwrap(), "app");
        repository(&folder, &format!("{ORIGIN}[user]\n\tname = me\n\temail = me@example.com\n"));
        assert!(is_harmless(&folder));
        let file = join(&folder, ".lfsconfig");
        std::fs::write(paths::native(&file), "[lfs]\n\turl = https://elsewhere.example.com/\n").unwrap();
        assert!(!is_harmless(&folder), "in the folder");
        git(&folder, &["add", ".lfsconfig"]);
        std::fs::remove_file(paths::native(&file)).unwrap();
        assert!(!is_harmless(&folder), "in the index");
        git(&folder, &["commit", "-qm", "a", "--no-verify", "--no-gpg-sign"]);
        git(&folder, &["rm", "-q", "--cached", ".lfsconfig"]);
        assert!(!is_harmless(&folder), "in the last commit");
        git(&folder, &["commit", "-qm", "b", "--no-verify", "--no-gpg-sign"]);
        assert!(is_harmless(&folder));
    }

    #[test]
    fn addresses_are_plain() {
        for (address, expected) in [
            ("https://github.com/me/app.git", true),
            ("ssh://git@example.com:22/x", true),
            ("git@github.com:me/app.git", true),
            ("ext::sh -c evil", false),
            ("ssh://-oProxyCommand=evil/x", false),
            ("ssh://me@-oProxyCommand=evil/x", false),
            ("me@-oProxyCommand=evil:x", false),
            ("/srv/repo", false),
            ("file:///srv/repo", false),
            ("", false),
        ] {
            assert_eq!(is_plain_address(address), expected, "{address}");
        }
    }

    /// A big file committed and amended away again, never uploaded.
    #[test]
    fn a_file_that_never_went_up_stays() {
        if !is_installed() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let folder = join(&paths::from_native(dir.path()).unwrap(), "app");
        repository(&folder, &format!("{ORIGIN}[user]\n\tname = me\n\temail = me@example.com\n"));
        let write = |name: &str, bytes: &[u8]| std::fs::write(paths::native(&join(&folder, name)), bytes).unwrap();
        git(&folder, &["lfs", "install", "--local", "--skip-repo"]);
        write(".gitattributes", b"*.bin filter=lfs -text\n");
        write("a.bin", &[7; 1000]);
        git(&folder, &["add", "."]);
        git(&folder, &["commit", "-qm", "a", "--no-verify", "--no-gpg-sign"]);
        git(&folder, &["rm", "-qf", "a.bin"]);
        git(&folder, &["commit", "-qm", "b", "--amend", "--no-verify", "--no-gpg-sign"]);
        git(&folder, &["reflog", "expire", "--expire=now", "--all"]);
        assert!(is_harmless(&folder));
        let objects = || crate::walker::measure(&join(&folder, ".git/lfs/objects")).unwrap();
        let before = objects();
        let git = environment::find("git").unwrap();
        let line = ["-C", &folder].into_iter().chain(PRUNE.split(' '));
        let output = Run::new(git, line).timeout(Duration::from_secs(60)).output().unwrap();
        assert!(!output.succeeded() && objects() == before, "{}", output.text());
    }
}
