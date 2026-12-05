//! What a finished build left behind for the device commands: values from
//! `sdkconfig` and the application ELF named in `project_description.json`.

use crate::fsx;
use miette::Result;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// `CONFIG_*` values from a generated `sdkconfig`, keys without the prefix
/// and strings unquoted.
#[derive(Debug, Default)]
pub struct Sdkconfig(BTreeMap<String, String>);

impl Sdkconfig {
    pub fn load(path: &Path) -> Result<Sdkconfig> {
        Ok(Self::parse(&fsx::read_to_string(path)?))
    }

    fn parse(text: &str) -> Sdkconfig {
        let mut map = BTreeMap::new();
        for line in text.lines() {
            let Some((k, v)) = line.strip_prefix("CONFIG_").and_then(|l| l.split_once('=')) else {
                continue;
            };
            let v = match v.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
                Some(s) => s.replace("\\\"", "\"").replace("\\\\", "\\"),
                None => v.to_owned(),
            };
            map.insert(k.to_owned(), v);
        }
        Sdkconfig(map)
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    pub fn is_set(&self, key: &str) -> bool {
        self.get(key) == Some("y")
    }

    pub fn int(&self, key: &str) -> Option<u64> {
        let v = self.get(key)?;
        match v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")) {
            Some(hex) => u64::from_str_radix(hex, 16).ok(),
            None => v.parse().ok(),
        }
    }
}

/// The application ELF, as `project_description.json` names it.
pub fn app_elf(build_dir: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(build_dir.join("project_description.json")).ok()?;
    let desc: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(build_dir.join(desc.get("app_elf")?.as_str()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sdkconfig() {
        let c = Sdkconfig::parse(
            "# x\nCONFIG_A=y\nCONFIG_B=\"say \\\"hi\\\"\"\nCONFIG_C=0x8000\n# CONFIG_D is not set\nCONFIG_E=115200\n",
        );
        assert!(c.is_set("A"));
        assert_eq!(c.get("B"), Some("say \"hi\""));
        assert_eq!(c.int("C"), Some(0x8000));
        assert_eq!(c.get("D"), None);
        assert_eq!(c.int("E"), Some(115200));
    }

    #[test]
    fn finds_the_app_elf() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("project_description.json"),
            r#"{"target": "esp32p4", "app_elf": "hello.elf", "monitor_baud": "115200",
                "monitor_toolprefix": "riscv32-esp-elf-", "min_rev": "301", "other": 1}"#,
        )
        .unwrap();
        assert_eq!(app_elf(dir.path()).unwrap(), dir.path().join("hello.elf"));
    }
}
