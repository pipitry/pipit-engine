//! Separate capability budgets for scripting, storage and physics.
use super::*;
use engine::standalone::exact;

pub(super) const CASES: &[(&str, &[&str])] = &[
    ("pipit-physics", &["", "default", "all"]),
    ("pipit-mod", &["", "default", "all"]),
    ("pipit-save", &["", "default", "all"]),
    (
        "pipit-quickjs",
        &[
            "",
            "default",
            "checksum",
            "build",
            "runtime",
            "serde",
            "build,runtime",
            "all",
        ],
    ),
];

// These test-only packages never enlarge a normal selection's budget.
pub(super) fn test_dependency(name: &str, dep: &str) -> bool {
    match name {
        "pipit-physics" => listed("serde_json itoa memchr zmij", dep),
        "pipit-save" => listed(
            "proptest autocfg bitflags cfg-if chacha20 core_detect cpufeatures getrandom libc
             num-traits r-efi rand rand_core rand_xorshift regex-syntax unarray",
            dep,
        ),
        _ => false,
    }
}

fn scripting(flags: &str, dep: &str, enabled: &str) -> bool {
    let serde = wants(flags, "serde");
    let runtime = wants(flags, "runtime") || serde;
    let vm = wants(flags, "build") || runtime;
    let digest = wants(flags, "checksum") || vm;
    match dep {
        "pipit-quickjs" => {
            let mut expected = if flags == "all" {
                "default,build,serde".to_owned()
            } else {
                flags.to_owned()
            };
            if digest {
                expected.push_str(",checksum");
            }
            if runtime {
                expected.push_str(",runtime");
            }
            exact(enabled, &expected)
        }
        "quickjs-oxide" => vm && exact(enabled, ""),
        "quickjs-oxide-core" => vm && exact(enabled, "default,image-encode"),
        "quickjs-oxide-regexp" => vm && exact(enabled, "default"),
        "blake3" => digest && exact(enabled, "default,std"),
        _ => {
            digest
                && listed(
                    "arrayvec cfg-if constant_time_eq cpufeatures libc cc find-msvc-tools shlex",
                    dep,
                )
                || vm
                    && listed(
                        "num-bigint num-integer num-traits autocfg hashbrown libm",
                        dep,
                    )
                || serde && (listed(SERDE, dep) || listed("serde_json itoa memchr zmij", dep))
        }
    }
}

pub(super) fn forbidden(
    _dev: bool,
    name: &str,
    flags: &str,
    dep: &str,
    enabled: &str,
) -> Option<bool> {
    let allowed = match name {
        "pipit-quickjs" => scripting(flags, dep, enabled),
        "pipit-mod" => match dep {
            "pipit-mod" => exact(enabled, if flags=="all" {"default"} else {flags}),
            "pipit-quickjs" => exact(enabled,""),
            _ => listed(SERDE,dep) || listed("block-buffer cfg-if cpufeatures crypto-common digest
                 generic-array itoa libc memchr semver serde_json serde_spanned sha2 toml toml_datetime
                 toml_parser typenum version_check winnow zmij",dep),
        },

        _ => return None,
    };
    Some(!allowed)
}

pub(super) fn required(name: &str, flags: &str, packages: &BTreeSet<&str>) -> Result<()> {
    if name == "pipit-mod" {
        ensure!(packages.contains("pipit-quickjs"), "missing mod protocol");
    }
    if name == "pipit-quickjs" {
        let vm = ["build", "runtime", "serde"]
            .into_iter()
            .any(|flag| wants(flags, flag));
        for (needed, deps) in [
            (vm, "quickjs-oxide quickjs-oxide-core quickjs-oxide-regexp"),
            (vm || wants(flags, "checksum"), "blake3"),
            (wants(flags, "serde"), "serde serde_json"),
        ] {
            for dep in deps.split_whitespace() {
                ensure!(!needed || packages.contains(dep), "{name}: missing {dep}");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mod_loads_only_the_protocol() {
        let check = |rows: &str| validate("pipit-mod", "", "all", rows);
        let root = "pipit-mod v0|";
        let rows = format!("{root}\npipit-quickjs v0|");
        check(&rows).unwrap();
        assert!(check(root).is_err());
        for extra in [
            "runtime",
            "checksum",
            "\npipit-engine v0|",
            "\nquickjs-oxide v0|",
        ] {
            assert!(check(&format!("{rows}{extra}")).is_err());
        }
    }
    #[test]
    fn scripting_selections_are_not_interchangeable() {
        let check = |flags, rows: &str| validate("pipit-quickjs", flags, "all", rows);
        let empty = "pipit-quickjs v0|";
        check("", empty).unwrap();
        let digest = format!("{empty}checksum\nblake3 v0|default,std");
        check("checksum", &digest).unwrap();
        let build = format!(
            "{empty}build,checksum\nblake3 v0|default,std\nquickjs-oxide v0|\nquickjs-oxide-core v0|default,image-encode\nquickjs-oxide-regexp v0|default"
        );
        check("build", &build).unwrap();
        let runtime = build.replace("build,", "runtime,");
        check("runtime", &runtime).unwrap();
        assert!(check("runtime", &build).is_err());
        assert!(check("build", &runtime).is_err());
        assert!(check("checksum", &format!("{digest}\nquickjs-oxide v0|")).is_err());
        assert!(check("build", &format!("{build}\nserde_json v0|")).is_err());
        assert!(check("build", &build.replace("quickjs-oxide v0|", "")).is_err());
        assert!(
            check(
                "build",
                &build.replace("quickjs-oxide v0|", "quickjs-oxide v0|default")
            )
            .is_err()
        );
        assert!(check("", &format!("{empty}\ncc v0|")).is_err());
    }
}
