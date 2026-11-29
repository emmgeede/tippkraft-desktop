//! #263: lokale Einstellungen dieses Rechners, nicht synchronisiert (`~/.config/tippkraft/einstellungen.json`).

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Einstellungen {
    /// Abfragen im Popup mit den zuletzt eingegebenen Werten vorbelegen (F42 AC-4). `{{$Variable}}` wirkt unabhängig davon.
    pub abfragen_vorbelegen: bool,
}

impl Default for Einstellungen {
    fn default() -> Self {
        Einstellungen { abfragen_vorbelegen: true }
    }
}

impl Einstellungen {
    /// Fehlt die Datei oder ist sie kaputt: Standard
    pub fn laden(pfad: &Path) -> Self {
        std::fs::read_to_string(pfad).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn speichern(&self, pfad: &Path) -> Result<(), String> {
        if let Some(d) = pfad.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::write(pfad, serde_json::to_string_pretty(self).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_an_und_bleibt_gespeichert_263() {
        let dir = std::env::temp_dir().join(format!("tk-einstellungen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pfad = dir.join("tippkraft/einstellungen.json");
        assert!(Einstellungen::laden(&pfad).abfragen_vorbelegen, "ohne Datei an");
        Einstellungen { abfragen_vorbelegen: false }.speichern(&pfad).unwrap();
        assert!(!Einstellungen::laden(&pfad).abfragen_vorbelegen, "aus bleibt aus");
        std::fs::write(&pfad, "kaputt").unwrap();
        assert!(Einstellungen::laden(&pfad).abfragen_vorbelegen, "kaputte Datei: Standard");
        std::fs::write(&pfad, "{}").unwrap();
        assert!(Einstellungen::laden(&pfad).abfragen_vorbelegen, "fehlender Schlüssel: Standard");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
