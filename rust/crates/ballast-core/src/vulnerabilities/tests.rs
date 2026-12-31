use std::cell::Cell;

use super::lockfiles::{Pins, cargo_lock, gemfile_lock, go_mod, package_lock, requirements};
use super::origins::Origins;
use super::*;
use crate::paths;

fn package(name: &str, version: &str) -> Package {
    Package { ecosystem: Ecosystem::Homebrew, name: name.into(), version: version.into(), source: "here".into() }
}

fn inventory(packages: &[(&str, &str)], excluded: usize) -> Inventory {
    Inventory { packages: packages.iter().map(|(n, v)| package(n, v)).collect(), excluded }
}

fn pins(packages: &[(&str, &str)], excluded: usize) -> Pins {
    Pins { packages: packages.iter().map(|(n, v)| ((*n).to_owned(), (*v).to_owned())).collect(), excluded }
}

#[test]
fn only_homebrews_own_releases_count() {
    let receipt = |tap: &str| json!({"source": {"tap": tap, "spec": "stable"}});
    assert!(inventory::is_core("3.0.1_2", &receipt("homebrew/core")));
    assert!(!inventory::is_core("HEAD-abc", &receipt("homebrew/core")));
    assert!(!inventory::is_core("1", &receipt("me/tools")) && !inventory::is_core("1", &json!({"source": {}})));
}

#[test]
fn reads_what_is_installed_and_counts_what_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let core = r#"{"source":{"tap":"homebrew/core","spec":"stable"}}"#;
    for (file, text) in [
        ("brew/Cellar/openssl@3/3.0.1_2/INSTALL_RECEIPT.json", core),
        ("brew/Cellar/openssl@3/3.0.1_3/INSTALL_RECEIPT.json", core),
        ("brew/Cellar/bad/1/x", ""),
        ("brew/Caskroom/firefox/x", ""),
        ("brew/lib/node_modules/@scope/tool/package.json", r#"{"name":"@scope/tool","version":"2.0.0"}"#),
        ("brew/lib/node_modules/own/package.json", r#"{"name":"own","version":"1","private":true}"#),
        (
            "brew/lib/node_modules/theirs/package.json",
            r#"{"name":"theirs","version":"1","publishConfig":{"registry":"https://npm.acme.test/"}}"#,
        ),
        ("home/.local/lib/python3.12/site-packages/local.dist-info/METADATA", "Name: local\nVersion: 1\n"),
        ("home/.local/lib/python3.12/site-packages/local.dist-info/direct_url.json", "{}"),
        ("brew/lib/ruby/gems/3.3.0/specifications/rack-protection-3.0.1.gemspec", ""),
        ("home/.local/lib/python3.12/site-packages/x.dist-info/METADATA", "Name: Flask\nVersion: 2.0\n\nName: no\n"),
        (
            "home/.cargo/.crates2.json",
            r#"{"installs":{"rg 14.1.1 (registry+https://github.com/rust-lang/crates.io-index)":{},"mine 1.0.0 (path+file:///x)":{}}}"#,
        ),
        ("home/projects/group/app/requirements.txt", "Flask==2.0\nrequests==2.31.0\n"),
        ("home/projects/app/node_modules/dep/requirements.txt", "hidden==1\n"),
        ("home/projects/a/b/c/d/requirements.txt", "toodeep==1\n"),
        ("more/go.mod", "module x\nrequire github.com/a/m v1.2.3\n"),
    ] {
        let path = dir.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let at = |name: &str| paths::from_native(&dir.path().join(name)).unwrap();
    let inventory = Inventory::read_from(&at("home"), &[at("brew")], &[at("more")], &Origins::default()).unwrap();
    let found: Vec<_> =
        inventory.packages.iter().map(|p| (p.ecosystem.name(), p.name.as_str(), p.version.as_str())).collect();
    assert_eq!(
        found,
        [
            ("Go", "github.com/a/m", "1.2.3"),
            ("Homebrew", "openssl@3", "3.0.1_2"),
            ("Homebrew", "openssl@3", "3.0.1_3"),
            ("PyPI", "Flask", "2.0"),
            ("PyPI", "requests", "2.31.0"),
            ("RubyGems", "rack-protection", "3.0.1"),
            ("crates.io", "rg", "14.1.1"),
            ("npm", "@scope/tool", "2.0.0"),
        ]
    );
    // bad, firefox, own, theirs, local and mine.
    assert_eq!(inventory.excluded, 6);
    assert_eq!(inventory.counts()[0], (Ecosystem::Homebrew, 2));
    assert!(Inventory::read_from(&at("empty"), &[], &[], &Origins::default()).is_err());
}

#[test]
fn lockfiles_give_public_packages_only() {
    let usual = Origins::default();
    let lock = r#"{"packages":{"":{"version":"1"},"node_modules/lodash":{"version":"4.17.20","resolved":"https://registry.npmjs.org/x"},
        "node_modules/a/node_modules/@s/b":{"version":"2","resolved":"https://registry.npmjs.org/y"},
        "node_modules/secret":{"version":"1","resolved":"https://npm.example.com/x"},
        "node_modules/alike":{"version":"1","resolved":"https://registry.npmjs.org.example.com/x"},
        "node_modules/unknown":{"version":"1"},"node_modules/linked":{"link":true}}}"#;
    let read = |origins: &Origins| {
        let mut read = package_lock(lock, origins);
        read.packages.sort();
        read
    };
    assert_eq!(read(&usual), pins(&[("@s/b", "2"), ("lodash", "4.17.20")], 3));
    let scoped = Origins { npm_scopes: vec!["@s".into()], ..Origins::default() };
    assert_eq!(read(&scoped), pins(&[("lodash", "4.17.20")], 4));
    let old = r#"{"dependencies":{"old":{"version":"1.0","resolved":"https://registry.npmjs.org/old"},"odd":{"version":"1"}}}"#;
    assert_eq!(package_lock(old, &usual), pins(&[("old", "1.0")], 1));
    assert_eq!(package_lock("{", &usual), Pins::default());

    let text = "version = 4\n[[package]]\nname = \"serde\"\nversion = \"1.0.1\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\
        [[package]]\nname = \"mine\"\nversion = \"0.1.0\"\n[[package]]\nname = \"private\"\nversion = \"1.0.0\"\nsource = \"registry+https://crates.example.com\"\n";
    assert_eq!(cargo_lock(text, &usual), pins(&[("serde", "1.0.1")], 1));

    let text = "PATH\n  remote: .\n  specs:\n    mine (0.1)\n\nGEM\n  remote: https://rubygems.org/\n  specs:\n    rack (2.2.3)\n      x (>= 1)\n    nokogiri (1.16.0-arm64-darwin)\n\nDEPENDENCIES\n    y (1)\n";
    assert_eq!(gemfile_lock(text, &usual), pins(&[("rack", "2.2.3"), ("nokogiri", "1.16.0")], 1));
    for remotes in [
        "  remote: https://gems.acme.test/\n  remote: https://rubygems.org/\n",
        "  remote: https://rubygems.org/\n  remote: https://gems.acme.test/\n",
        "  remote: https://rubygems.org.acme.test/\n",
    ] {
        assert_eq!(gemfile_lock(&format!("GEM\n{remotes}  specs:\n    a (1)\n"), &usual), pins(&[], 1), "{remotes}");
    }
}

#[test]
fn an_index_of_someones_own_keeps_a_requirements_file_here() {
    let usual = Origins::default();
    let pinned = "# note==1\nFlask[async] == 2.0 ; python_version > '3'\nidna==3.4 \\\n    --hash=x\nloose>=1\n";
    let public = pins(&[("Flask", "2.0"), ("idna", "3.4")], 0);
    assert_eq!(requirements(pinned, &usual), public);
    assert_eq!(requirements(&format!("--index-url https://pypi.org/simple\n{pinned}"), &usual), public);
    for option in [
        "-i https://pip.acme.test/simple",
        "--index-url=https://pip.acme.test/simple",
        "--extra-index-url https://pypi.org.acme.test/simple",
        "--find-links ./wheels",
        "-r private.txt",
    ] {
        assert_eq!(requirements(&format!("{pinned}{option}\n"), &usual), pins(&[], 2), "{option}");
    }
    assert_eq!(requirements(pinned, &Origins { python: true, ..Origins::default() }), pins(&[], 2));
}

#[test]
fn go_modules_need_a_public_home() {
    let text = "module m\nrequire github.com/b/c v1.0.0\nrequire (\n// old v1\n\tgolang.org/x/net v2.0.0 // indirect\n\
        \tgit.acme.test/team/tool v1.0.0\n\tgithub.com/acme/secret v1.0.0\n\tgithub.com/d/forked v1.0.0\n\tgithub.com/d/inline v1.0.0\n)\n\
        replace github.com/d/inline => ../inline\nreplace (\n\tgithub.com/d/forked v1.0.0 => github.com/acme/forked v1.0.1\n)\nexclude github.com/z/z v9\n";
    let origins = Origins { go_patterns: vec!["*.corp.test".into(), "github.com/acme".into()], ..Origins::default() };
    let expected = pins(&[("github.com/b/c", "1.0.0"), ("golang.org/x/net", "2.0.0")], 4);
    assert_eq!(go_mod(text, &origins), expected);
    assert_eq!(go_mod(text, &Origins { go: true, ..Origins::default() }).packages, []);
}

#[test]
fn this_accounts_settings_say_what_is_private() {
    let read = |file: &str, text: &str, variable: (&str, &str)| {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        let home = paths::from_native(home.path()).unwrap();
        Origins::read(&home, &[], &|name| (name == variable.0).then(|| variable.1.to_owned()))
    };
    let none = ("", "");
    let npm = read(".npmrc", "@acme:registry=https://npm.acme.test/\nregistry = https://registry.npmjs.org/\n", none);
    assert!(npm.is_public_npm("lodash") && npm.is_public_npm("@babel/core") && !npm.is_public_npm("@acme/x"));
    assert!(!read(".npmrc", "registry=http://registry.npmjs.org.acme.test/", none).is_public_npm("lodash"));
    assert!(read("x", "", ("NPM_CONFIG_REGISTRY", "https://npm.acme.test")).npm);
    assert!(read(".config/pip/pip.conf", "[global]\nextra-index-url = https://pip.acme.test/\n", none).python);
    assert!(read(".config/uv/uv.toml", "[[index]]\nurl = \"https://pip.acme.test\"\n", none).python);
    assert!(read("x", "", ("PIP_INDEX_URL", "https://pip.acme.test")).python);
    assert!(read(".gemrc", ":sources:\n- https://rubygems.org/\n- https://gems.acme.test/\n", none).ruby);
    assert!(read(".cargo/config.toml", "[source.crates-io]\nreplace-with = \"acme\"\n", none).cargo);
    let go = read(".config/go/env", "GOPRIVATE=github.com/acme/*,*.acme.test\n", none);
    assert!(go.is_public_go("github.com/other/x") && !go.is_public_go("github.com/acme/x/v2"));
    assert!(!read("x", "", ("GOPRIVATE", "github.com/acme")).is_public_go("github.com/acme/x"));
    assert!(read("x", "", ("GOSUMDB", "off")).go && read("x", "", ("GOPROXY", "https://go.acme.test,direct")).go);
    assert!(!read("x", "", ("GOPROXY", "https://proxy.golang.org,direct")).go);
}

#[test]
fn pages_keep_their_package_and_repeats_count_once() {
    let calls = Cell::new(0);
    let report = check_with(&inventory(&[("a", "1"), ("b", "2")], 1), &CancelFlag::new(), |body| {
        calls.set(calls.get() + 1);
        let text = String::from_utf8(body).unwrap();
        assert!(!text.contains("here"), "where a package was found stays here");
        let queries = serde_json::from_str::<Value>(&text).unwrap()["queries"].clone();
        if calls.get() == 1 {
            assert_eq!(queries[0], json!({"package": {"name": "a", "ecosystem": "Homebrew"}, "version": "1"}));
            return Ok(br#"{"results":[{"vulns":[{"id":"BREW-1"}],"next_page_token":"next"},{}]}"#.to_vec());
        }
        assert_eq!((queries.as_array().unwrap().len(), &queries[0]["page_token"]), (1, &json!("next")));
        assert_eq!(queries[0]["package"]["name"], "a");
        Ok(br#"{"results":[{"vulns":[{"id":"BREW-1"},{"id":"BREW-2"}]}]}"#.to_vec())
    });
    let report = report.unwrap();
    assert_eq!((report.checked, report.excluded, report.matches.len()), (2, 1, 2));
    assert!(report.matches.iter().all(|m| m.package.name == "a"));
    assert_eq!(report.matches[1].url(), "https://osv.dev/vulnerability/BREW-2");
}

#[test]
fn an_incomplete_answer_is_never_an_all_clear() {
    let ask = |answer: &'static str| {
        check_with(&inventory(&[("a", "1")], 0), &CancelFlag::new(), |_| Ok(answer.as_bytes().to_vec()))
    };
    for bad in [
        r#"{"results":[]}"#,
        r#"{"error":"unavailable"}"#,
        "<html>",
        r#"{"results":[{"vulns":[{"id":""}]}]}"#,
        r#"{"results":[{"next_page_token":"again"}]}"#,
    ] {
        assert!(ask(bad).is_err(), "{bad}");
    }
    assert!(ask(r#"{"results":[{}]}"#).unwrap().matches.is_empty());
}

#[test]
fn nothing_is_sent_for_nothing_or_once_cancelled() {
    let never = |_| panic!("must not be sent");
    assert_eq!(check_with(&inventory(&[], 3), &CancelFlag::new(), never).unwrap().checked, 0);
    let cancel = CancelFlag::new();
    cancel.set();
    assert!(matches!(check_with(&inventory(&[("a", "1")], 0), &cancel, never), Err(Error::Cancelled)));
}
