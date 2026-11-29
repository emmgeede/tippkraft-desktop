//! Protokoll für den Support (emmgeede/tippkraft#260): Ereignisse, Zeiten, Fehler, nie Inhalte.
//!
//! Zeilen entstehen nur über `protokoll!` mit festem Ereignisnamen (Literal) und Feldern aus Zahlen,
//! festen Wörtern, app_id, Gerätenamen und Fehlertexten. Getippter Text, Bausteininhalte,
//! Abfragewerte, Zwischenablage und Fenstertitel haben keinen Weg hinein.
//! Der Tastenpfad schickt nur in einen Kanal (`try_send`, blockiert nie), ein eigener Thread schreibt.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, SystemTime};

use crate::engine::Entscheidung;
use crate::format::Aktion;

/// Eine Protokolldatei wird ab 1 MB rotiert, dazu höchstens 4 alte: zusammen höchstens 5 MB (AC-4)
pub const GRENZE: u64 = 1024 * 1024;
const ALTE: usize = 4;
pub const DATEI: &str = "tippkraft.log";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stufe {
    Info,
    Warnung,
    Fehler,
}

impl Stufe {
    fn wort(self) -> &'static str {
        match self {
            Stufe::Info => "INFO ",
            Stufe::Warnung => "WARN ",
            Stufe::Fehler => "ERROR",
        }
    }
}

/// Feldwerte. Freier Text nur als `App`, `Name` und `Fehler`, jeweils bereinigt.
#[derive(Debug, Clone)]
pub enum Wert {
    Zahl(i128),
    Ja(bool),
    /// feste Wörter aus dem Code (`&'static str`), nie aus Eingaben
    Wort(&'static str),
    App(String),
    Name(String),
    Fehler(String),
}

macro_rules! zahl {
    ($($t:ty),*) => { $(impl From<$t> for Wert { fn from(n: $t) -> Self { Wert::Zahl(n as i128) } })* };
}
zahl!(usize, u64, u32, u16, u8, i64, i32, u128);

impl From<bool> for Wert {
    fn from(b: bool) -> Self {
        Wert::Ja(b)
    }
}

impl From<&'static str> for Wert {
    fn from(w: &'static str) -> Self {
        Wert::Wort(w)
    }
}

fn behalten(s: &str, erlaubt: impl Fn(char) -> bool, max: usize) -> String {
    s.chars().map(|c| if erlaubt(c) { c } else { '_' }).take(max).collect()
}

impl Wert {
    /// app_id des Fensters (nie der Titel); `-` ohne Fenster
    pub fn app(a: Option<&str>) -> Wert {
        Wert::App(a.map_or("-".into(), |a| behalten(a, |c| c.is_ascii_alphanumeric() || "._-:/".contains(c), 80)))
    }
    /// Gerätename, Desktop-Umgebung o. Ä. aus der Umgebung, nicht aus Eingaben
    pub fn name(n: &str) -> Wert {
        Wert::Name(behalten(n, |c| c.is_alphanumeric() || " ._-:/()+".contains(c), 64))
    }
    /// Fehlermeldung aus dem Code oder vom System, Home-Verzeichnis als `~`
    pub fn fehler(e: &dyn std::fmt::Display) -> Wert {
        Wert::Fehler(behalten(&ohne_home(&e.to_string()), |c| !c.is_control() && c != '"', 200))
    }
}

impl std::fmt::Display for Wert {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Wert::Zahl(n) => write!(f, "{n}"),
            Wert::Ja(b) => write!(f, "{b}"),
            Wert::Wort(w) => write!(f, "{w}"),
            Wert::App(a) => write!(f, "{a}"),
            Wert::Name(n) | Wert::Fehler(n) => write!(f, "\"{n}\""),
        }
    }
}

fn home() -> Option<String> {
    std::env::var("HOME").ok().filter(|h| h.len() > 1)
}

/// Pfade mit dem Home-Verzeichnis werden als `~` geschrieben
pub fn ohne_home(s: &str) -> String {
    match home() {
        Some(h) => s.replace(h.trim_end_matches('/'), "~"),
        None => s.to_string(),
    }
}

/// Eine Zeile: Zeitstempel (ms, mit UTC-Offset), Stufe, Ereignis, Felder
pub fn zeile(zeit: SystemTime, stufe: Stufe, name: &str, felder: &[(&str, Wert)]) -> String {
    let zeit: chrono::DateTime<chrono::Local> = zeit.into();
    let mut z = format!("{} {} {name}", zeit.format("%Y-%m-%dT%H:%M:%S%.3f%:z"), stufe.wort());
    for (k, v) in felder {
        z += &format!(" {k}={v}");
    }
    z.push('\n');
    z
}

/// `$XDG_STATE_HOME/tippkraft`, Standard `~/.local/state/tippkraft` (AC-1)
pub fn verzeichnis() -> PathBuf {
    match std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        Some(s) => PathBuf::from(s).join("tippkraft"),
        None => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state/tippkraft"),
    }
}

enum Nachricht {
    Zeile(SystemTime, Stufe, &'static str, Vec<(&'static str, Wert)>),
    Leeren(mpsc::Sender<()>),
}

static KANAL: OnceLock<SyncSender<Nachricht>> = OnceLock::new();

/// Im Daemon einmal aufrufen. Andere Prozesse (Popup, connect, …) schreiben nicht in die Datei.
pub fn starten(verzeichnis: PathBuf) {
    let (tx, rx) = mpsc::sync_channel(4096);
    if KANAL.set(tx).is_ok() {
        std::thread::spawn(move || schreiben(rx, Schreiber::neu(verzeichnis, GRENZE)));
    }
}

fn schreiben(rx: Receiver<Nachricht>, mut s: Schreiber) {
    for n in rx {
        match n {
            Nachricht::Zeile(zeit, stufe, name, felder) => {
                let z = zeile(zeit, stufe, name, &felder);
                // Das Journal bekommt Warnungen und Fehler weiterhin
                if stufe >= Stufe::Warnung {
                    eprint!("tippkraft: {z}");
                }
                s.schreiben(&z);
            }
            Nachricht::Leeren(fertig) => drop(fertig.send(())),
        }
    }
}

/// Nicht blockierend. Ohne `starten` (Kommandozeile) gehen nur Warnungen und Fehler nach stderr.
pub fn ereignis(stufe: Stufe, name: &'static str, felder: Vec<(&'static str, Wert)>) {
    match KANAL.get() {
        // voll (Schreiber hängt, Platte langsam): Zeile verwerfen statt das Tippen zu bremsen (AC-7)
        Some(k) => drop(k.try_send(Nachricht::Zeile(SystemTime::now(), stufe, name, felder))),
        None if stufe >= Stufe::Warnung => eprint!("tippkraft: {}", zeile(SystemTime::now(), stufe, name, &felder)),
        None => {}
    }
}

/// Wartet kurz, bis alles Gesendete geschrieben ist (vor `exit` und vor dem Export)
pub fn leeren() {
    if let Some(k) = KANAL.get() {
        let (tx, rx) = mpsc::channel();
        if k.try_send(Nachricht::Leeren(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_millis(500));
        }
    }
}

/// `protokoll!(Info, "ereignis", feld = wert, …)`: Name muss ein Literal sein, Werte siehe `Wert`.
#[macro_export]
macro_rules! protokoll {
    ($stufe:ident, $name:literal $(, $k:ident = $v:expr)* $(,)?) => {
        $crate::protokoll::ereignis($crate::protokoll::Stufe::$stufe, $name, vec![$((stringify!($k), $crate::protokoll::Wert::from($v))),*])
    };
}

/// Schreibt in `tippkraft.log`, rotiert nach `.1` … `.4`. Fehler (Platte voll, keine Rechte) meldet er einmal und macht weiter (AC-7).
pub struct Schreiber {
    verzeichnis: PathBuf,
    grenze: u64,
    datei: Option<File>,
    groesse: u64,
    gemeldet: bool,
}

impl Schreiber {
    pub fn neu(verzeichnis: PathBuf, grenze: u64) -> Self {
        Schreiber { verzeichnis, grenze, datei: None, groesse: 0, gemeldet: false }
    }

    fn pfad(&self, n: usize) -> PathBuf {
        let d = self.verzeichnis.join(DATEI);
        if n == 0 { d } else { d.with_extension(format!("log.{n}")) }
    }

    fn oeffnen(&mut self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.verzeichnis)?;
        let _ = std::fs::set_permissions(&self.verzeichnis, std::fs::Permissions::from_mode(0o700));
        let f = OpenOptions::new().create(true).append(true).mode(0o600).open(self.pfad(0))?;
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        self.groesse = f.metadata()?.len();
        self.datei = Some(f);
        Ok(())
    }

    fn rotieren(&mut self) -> std::io::Result<()> {
        self.datei = None;
        for n in (1..ALTE).rev() {
            let _ = std::fs::rename(self.pfad(n), self.pfad(n + 1));
        }
        std::fs::rename(self.pfad(0), self.pfad(1))?;
        self.oeffnen()
    }

    pub fn schreiben(&mut self, zeile: &str) {
        let r = (|| {
            if self.datei.is_none() {
                self.oeffnen()?;
            }
            if self.groesse > 0 && self.groesse + zeile.len() as u64 > self.grenze {
                self.rotieren()?;
            }
            self.datei.as_mut().expect("geöffnet").write_all(zeile.as_bytes())?;
            self.groesse += zeile.len() as u64;
            Ok::<(), std::io::Error>(())
        })();
        if let Err(e) = r {
            self.datei = None; // beim nächsten Mal neu versuchen
            if !self.gemeldet {
                self.gemeldet = true;
                eprintln!("tippkraft: log not writable ({}): {e}", ohne_home(&self.verzeichnis.display().to_string()));
            }
        }
    }
}

// ---------- Ereignisse mit Inhalten: nur Zahlen ins Protokoll ----------

fn zeichen(aktionen: &[Aktion]) -> usize {
    aktionen.iter().map(|a| match a { Aktion::Text(t) | Aktion::Html { text: t, .. } => t.chars().count(), Aktion::Taste(..) => 0 }).sum()
}

/// Kürzel hat ausgelöst: Art, Anzahl Rücktasten, Aktionen und Zeichen, nie Text oder Titel
pub fn entscheidung(e: &Entscheidung, sofort: bool, app: Option<&str>) {
    match e {
        Entscheidung::Durchlassen => {}
        Entscheidung::Ersetzen { loeschen, aktionen } => {
            let (anzahl, n, formatiert) = (aktionen.len(), zeichen(aktionen), aktionen.iter().any(|a| matches!(a, Aktion::Html { .. })));
            protokoll!(Info, "shortcut_replace", delete = *loeschen, actions = anzahl, chars = n, formatted = formatiert, immediate = sofort, app = Wert::app(app));
        }
        Entscheidung::Popup { loeschen, html: h, .. } => {
            protokoll!(Info, "popup_open", delete = *loeschen, formatted = h.is_some(), immediate = sofort, app = Wert::app(app));
        }
    }
}

/// Popup geschlossen: ausgefüllt oder abgebrochen, Anzahl Felder und Zeichen der Ausgabe
pub fn popup_fertig(felder: Option<usize>, loeschen: usize, aktionen: &[Aktion]) {
    let n = zeichen(aktionen);
    protokoll!(Info, "popup_close", filled = felder.is_some(), fields = felder.unwrap_or(0), delete = loeschen, chars = n);
}

pub fn verbindung(v: crate::sync::Verbindung) -> &'static str {
    use crate::sync::Verbindung::*;
    match v {
        NichtAngemeldet => "not_connected",
        Verbunden => "connected",
        Offline => "offline",
        TokenUngueltig => "token_invalid",
        ServerNeuer => "server_newer",
        TarifGrenze => "plan_limit",
    }
}

// ---------- Export (AC-5, AC-6, AC-8) ----------

/// Kopf, dann alle Protokolldateien vom ältesten zum neuesten. Ohne Protokoll nur Kopf und `leer`.
pub fn export(verzeichnis: &Path, kopf: &str, leer: &str) -> String {
    let s = Schreiber::neu(verzeichnis.to_path_buf(), GRENZE);
    let teile: Vec<String> = (0..=ALTE).rev().filter_map(|n| std::fs::read_to_string(s.pfad(n)).ok()).filter(|t| !t.is_empty()).collect();
    let rumpf = if teile.is_empty() { format!("{leer}\n") } else { teile.concat() };
    ohne_home(&format!("{}\n\n{rumpf}", kopf.trim_end()))
}

/// Download-Ordner laut `xdg-user-dir DOWNLOAD`, sonst Home
pub fn download_ordner() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    std::process::Command::new("xdg-user-dir")
        .arg("DOWNLOAD")
        .output()
        .ok()
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .filter(|p| p.is_absolute() && p.is_dir() && *p != Path::new("/"))
        .unwrap_or(home)
}

/// Legt `tippkraft-protokoll-<JJJJ-MM-TT-HHMM>.txt` an; gibt es die schon, mit Sekunden (und Zähler), nie überschreiben
pub fn speichern(ordner: &Path, inhalt: &str, jetzt: chrono::DateTime<chrono::Local>) -> std::io::Result<PathBuf> {
    let basis = format!("tippkraft-protokoll-{}", jetzt.format("%Y-%m-%d-%H%M"));
    let sek = jetzt.format("%S");
    for n in 0.. {
        let name = match n {
            0 => format!("{basis}.txt"),
            1 => format!("{basis}-{sek}.txt"),
            n => format!("{basis}-{sek}-{n}.txt"),
        };
        let pfad = ordner.join(name);
        match OpenOptions::new().write(true).create_new(true).mode(0o600).open(&pfad) {
            Ok(mut f) => return f.write_all(inhalt.as_bytes()).map(|_| pfad),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

/// Prozent-Kodierung für `mailto:` (RFC 6068)
pub fn url_kodieren(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tk-protokoll-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn zeile_hat_zeit_in_ms_stufe_und_ereignis_ac1() {
        let z = zeile(SystemTime::UNIX_EPOCH + Duration::from_millis(1_234), Stufe::Warnung, "focus", &[("app", Wert::app(Some("org.gnome.TextEditor"))), ("n", Wert::from(3usize))]);
        // 1970-01-01T01:00:01.234+01:00 WARN  focus app=org.gnome.TextEditor n=3
        let (zeit, rest) = z.split_once(' ').unwrap();
        assert!(chrono::DateTime::parse_from_str(zeit, "%Y-%m-%dT%H:%M:%S%.3f%:z").is_ok(), "{zeit}");
        assert!(zeit.contains(":01.234"), "{zeit}");
        assert_eq!(rest, "WARN  focus app=org.gnome.TextEditor n=3\n");
    }

    #[test]
    fn freie_werte_werden_bereinigt() {
        assert_eq!(Wert::app(Some("a b\"\nc")).to_string(), "a_b__c");
        assert_eq!(Wert::app(None).to_string(), "-");
        assert_eq!(Wert::fehler(&"x\"y\nz").to_string(), "\"x_y_z\"");
    }

    #[test]
    fn home_wird_zu_tilde() {
        let h = std::env::var("HOME").unwrap();
        assert_eq!(ohne_home(&format!("{h}/.local/state/x")), "~/.local/state/x");
        assert!(!Wert::fehler(&format!("open {h}/a: denied")).to_string().contains(&h));
    }

    #[test]
    fn rotation_haelt_hoechstens_fuenf_dateien_ac4() {
        let d = tmp("rot");
        let mut s = Schreiber::neu(d.clone(), 100);
        let z = "x".repeat(39) + "\n"; // 40 Bytes, 2 pro Datei
        for _ in 0..40 {
            s.schreiben(&z);
        }
        let mut namen: Vec<String> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        namen.sort();
        assert_eq!(namen, ["tippkraft.log", "tippkraft.log.1", "tippkraft.log.2", "tippkraft.log.3", "tippkraft.log.4"]);
        for n in &namen {
            let m = std::fs::metadata(d.join(n)).unwrap();
            assert!(m.len() <= 100, "{n}: {}", m.len());
            assert_eq!(m.permissions().mode() & 0o777, 0o600, "{n}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn nicht_schreibbar_laeuft_weiter_ac7() {
        // Verzeichnis ist eine Datei: Öffnen schlägt jedes Mal fehl, darf aber nie panicken
        let d = tmp("kaputt");
        std::fs::write(&d, "").unwrap();
        let mut s = Schreiber::neu(d.clone(), GRENZE);
        s.schreiben("a\n");
        s.schreiben("b\n");
        assert!(s.gemeldet);
        let _ = std::fs::remove_file(&d);
    }

    #[test]
    fn export_ohne_protokoll_nur_kopf_ac8() {
        let d = tmp("leer");
        assert_eq!(export(&d, "tippkraft 1.0\n", "Kein Protokoll vorhanden"), "tippkraft 1.0\n\nKein Protokoll vorhanden\n");
    }

    #[test]
    fn export_alt_vor_neu_ac5() {
        let d = tmp("export");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("tippkraft.log.2"), "eins\n").unwrap();
        std::fs::write(d.join("tippkraft.log.1"), "zwei\n").unwrap();
        std::fs::write(d.join("tippkraft.log"), "drei\n").unwrap();
        assert_eq!(export(&d, "K", "-"), "K\n\neins\nzwei\ndrei\n");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn speichern_ueberschreibt_nie() {
        let d = tmp("speichern");
        std::fs::create_dir_all(&d).unwrap();
        let t = chrono::DateTime::parse_from_rfc3339("2026-11-29T14:03:27+01:00").unwrap().with_timezone(&chrono::Local);
        let a = speichern(&d, "a", t).unwrap();
        let b = speichern(&d, "b", t).unwrap();
        let c = speichern(&d, "c", t).unwrap();
        let name = |p: &PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
        let basis = format!("tippkraft-protokoll-{}", t.format("%Y-%m-%d-%H%M"));
        assert_eq!(name(&a), format!("{basis}.txt"));
        assert_eq!(name(&b), format!("{basis}-27.txt"));
        assert_eq!(name(&c), format!("{basis}-27-2.txt"));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a");
        assert_eq!(std::fs::metadata(&a).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn mailto_kodierung() {
        assert_eq!(url_kodieren("tippkraft Protokoll 0.1.27"), "tippkraft%20Protokoll%200.1.27");
        assert_eq!(url_kodieren("ä&="), "%C3%A4%26%3D");
    }

    /// AC-3: Geheimwerte laufen durch die Ereignis-API (Kürzel, Popup, Zwischenablage, Fokus, Fehler)
    /// und kommen weder im Protokoll noch im Export vor. Einziger Test, der den globalen Schreiber startet.
    #[test]
    fn keine_inhalte_in_protokoll_und_export_ac3() {
        use std::collections::HashMap;
        let geheim = ["GEHEIM-123", "PASSWORT-456", "ABLAGE-789", "Hallo Welt normal", "Fenstertitel Entwurf", ";gh"];
        let d = tmp("ac3");
        starten(d.clone());

        // Kürzel ;gh mit Inhalt GEHEIM-123, Zwischenablage ABLAGE-789 als formatierter Teil
        let ersetzen = Entscheidung::Ersetzen { loeschen: 3, aktionen: vec![Aktion::Text("GEHEIM-123".into()), Aktion::Html { html: "<b>ABLAGE-789</b>".into(), text: "ABLAGE-789".into() }] };
        entscheidung(&ersetzen, true, Some("org.mail"));
        // Popup mit Titel und Abfrage, ausgefüllt mit PASSWORT-456
        let popup = Entscheidung::Popup { titel: "Fenstertitel Entwurf ;gh".into(), loeschen: 3, inhalt: "GEHEIM-123 {{pw}} {{clipboard}}".into(), html: None, gross: false, abbruch: vec![Aktion::Text(";gh".into())] };
        entscheidung(&popup, false, Some("org.mail"));
        let werte: HashMap<String, String> = [("pw".to_string(), "PASSWORT-456".to_string())].into();
        popup_fertig(Some(werte.len()), 3, &[Aktion::Text("GEHEIM-123 PASSWORT-456 ABLAGE-789".into())]);
        // normaler Text danach: das Protokoll bekommt keine Tasten, nur Durchlassen
        for _ in "Hallo Welt normal".chars() {
            entscheidung(&Entscheidung::Durchlassen, false, Some("org.mail"));
        }
        protokoll!(Info, "focus", app = Wert::app(Some("org.mail")));
        protokoll!(Fehler, "output_failed", error = Wert::fehler(&"Compositor kann keine virtuelle Tastatur"));
        leeren();

        let datei = std::fs::read_to_string(d.join(DATEI)).unwrap();
        let export = export(&d, "tippkraft test", "-");
        for text in [&datei, &export] {
            for g in geheim {
                assert!(!text.contains(g), "{g} im Protokoll:\n{text}");
            }
        }
        for ereignis in ["shortcut_replace", "popup_open", "popup_close", "focus app=org.mail", "output_failed", "chars=20", "fields=1"] {
            assert!(datei.contains(ereignis), "{ereignis} fehlt:\n{datei}");
        }
        assert_eq!(datei.lines().count(), 5, "Durchlassen schreibt nichts:\n{datei}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// AC-3, Erzwingung im Code: kein `protokoll!` bekommt Inhalts-Variablen
    #[test]
    fn protokoll_aufrufe_ohne_inhaltsvariablen() {
        let verboten = ["inhalt", "text", "werte", "titel", "aktionen", "eingabe", "html", "abbruch", "email", "token"];
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut aufrufe = 0;
        for e in std::fs::read_dir(src).unwrap() {
            let p = e.unwrap().path();
            let code = std::fs::read_to_string(&p).unwrap();
            for (i, _) in code.match_indices("protokoll!(") {
                let aufruf = &code[i..i + code[i..].find(");").unwrap_or(code.len() - i)];
                if aufruf.contains("$stufe") {
                    continue; // Makrodefinition
                }
                aufrufe += 1;
                // nur Werte rechts von `=` prüfen, Feldnamen wie `html = …` sind feste Wörter
                for wert in aufruf.split(',').skip(2).filter_map(|f| f.split_once('=').map(|(_, w)| w)) {
                    for w in wert.split(|c: char| !c.is_alphanumeric() && c != '_') {
                        assert!(!verboten.contains(&w), "{}: protokoll! mit `{w}`: {aufruf}", p.display());
                    }
                }
            }
        }
        assert!(aufrufe > 10, "nur {aufrufe} Aufrufe gefunden");
    }
}
