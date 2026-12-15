//! Übersetzungen am Desktop (F15): Englisch als Basis, Deutsch.
//! Die Sprache kommt aus dem Stand (Account), sonst aus TIPPKRAFT_SPRACHE oder der Systemsprache.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sprache {
    En,
    De,
}

impl Sprache {
    pub fn aus_code(code: &str) -> Option<Sprache> {
        match code {
            "en" => Some(Sprache::En),
            "de" => Some(Sprache::De),
            _ => None,
        }
    }

    /// TIPPKRAFT_SPRACHE, sonst LC_ALL / LC_MESSAGES / LANG: beginnt mit "de" → Deutsch, sonst Englisch
    pub fn aus_umgebung() -> Sprache {
        if let Some(s) = std::env::var("TIPPKRAFT_SPRACHE").ok().and_then(|v| Sprache::aus_code(&v)) {
            return s;
        }
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|v| std::env::var(v).ok()).find(|v| !v.is_empty()).unwrap_or_default();
        if locale.starts_with("de") { Sprache::De } else { Sprache::En }
    }

    /// Sprache aus dem Stand, sonst Umgebung
    pub fn fuer(stand_sprache: Option<&str>) -> Sprache {
        stand_sprache.and_then(Sprache::aus_code).unwrap_or_else(Sprache::aus_umgebung)
    }
}

static AKTUELL: AtomicU8 = AtomicU8::new(0);

/// Sprache für Meldungen der Kommandozeile und des Daemons
pub fn setzen(s: Sprache) {
    AKTUELL.store(s as u8, Ordering::Relaxed);
}

pub fn aktuell() -> Sprache {
    if AKTUELL.load(Ordering::Relaxed) == Sprache::De as u8 { Sprache::De } else { Sprache::En }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum T {
    Hilfe,
    LaeuftNicht,
    LaeuftSchon,
    Pausiert,
    Aktiv,
    StatusZeile,
    VerbNichtAngemeldet,
    VerbVerbunden,
    VerbOffline,
    VerbTokenUngueltig,
    VerbTarifGrenze,
    VerbServerNeuer,
    KurzNichtVerbunden,
    KurzVerbunden,
    KurzOffline,
    KurzTokenUngueltig,
    KurzTarifGrenze,
    KurzServerNeuer,
    TrayAktiv,
    TrayPausiert,
    TrayBausteine,
    TrayPausieren,
    TrayFortsetzen,
    TrayUebersicht,
    TrayWebtool,
    TrayAusschliessen,
    TrayAusschliessenAus,
    TrayUpdate,
    Tastenkuerzel,
    KuerzelFrage,
    KuerzelEingerichtet,
    KuerzelBelegt,
    KuerzelFehler,
    TastenDesktop,
    AusschlussGnome,
    TrayGnome,
    UpdateStatus,
    UpdatePaket,
    TrayNeuVerbinden,
    TrayBeenden,
    BrowserOeffnet,
    VerbundenMit,
    VerbindenAbgebrochen,
    KeineRueckmeldung,
    SeiteVerbunden,
    SeiteAbgebrochen,
    SeiteFehler,
    SeiteUnbekannt,
    TokenWiderrufen,
    ServerNichtErreichbar,
    BitteHttps,
    UrlSchema,
    Eingerichtet,
    SchonVerbunden,
    LoginWeg,
    PopupBaustein,
    PopupVorschau,
    PopupEinfuegen,
    PopupAbbrechen,
    PopupTasten,
    PopupNichts,
    PopupPflicht,
    PopupZahl,
    PopupEmail,
    UebTitel,
    UebAnzahl,
    UebVonN,
    UebSuchen,
    UebKeineTreffer,
    UebLeer,
    UebLoestNicht,
    AuslSofort,
    AuslLeertaste,
    AuslEnter,
    AuslTab,
    KontoAktivEntfernen,
    FokusFehlt,
    FokusFehltAblage,
    KontoKeine,
    KontoUnbekannt,
    KontoGewechselt,
    KontoEntfernt,
    KontoHinweis,
    KontoZweitesFrei,
    TrayKonto,
    // #260: Protokoll für den Support
    TrayProtokoll,
    TrayVorbelegen,
    ProtokollLeer,
    ProtokollGespeichert,
    ProtokollFehler,
    MailBetreff,
    MailText,
    LogsHilfe,
}

/// Text in der Sprache `s`. Platzhalter in Texten: {0}, {1}, … (siehe `f`)
pub fn text(s: Sprache, t: T) -> &'static str {
    use T::*;
    let (en, de) = match t {
        Hilfe => (
            "tippkraft – text expander for Linux

  tippkraft setup        Install, set up autostart, start and connect to your account
  tippkraft setup --shortcuts   Ask again about the keyboard shortcuts
  tippkraft connect      Connect to your account (opens the browser, confirm there)
  tippkraft account      List connected accounts; tippkraft account <n|email> switches,
                         tippkraft account remove <n|email> forgets one on this computer
  tippkraft status       Show the current state
  tippkraft pause        Pause or resume (releases the keyboard)
  tippkraft overview     Show and filter all snippets (Mod+Alt+Space)
  tippkraft focus        Show the name of each window you click into (for excluded apps)
  tippkraft logs         Save the log for support (tippkraft logs --help)
  tippkraft run [--delay MS] [--state FILE] [--device /dev/input/eventN] [--dry-run]

Emergency stop: left Ctrl + left Alt + Backspace quits tippkraft immediately.",
            "tippkraft – Textexpander für Linux

  tippkraft setup        Installieren, Autostart einrichten, starten und mit dem Konto verbinden
  tippkraft setup --shortcuts   Erneut nach den Tastenkürzeln fragen
  tippkraft connect      Mit dem Konto verbinden (öffnet den Browser, dort bestätigen)
  tippkraft account      Verbundene Konten anzeigen; tippkraft account <nr|e-mail> wechselt,
                         tippkraft account remove <nr|e-mail> vergisst eins auf diesem Rechner
  tippkraft status       Zustand anzeigen
  tippkraft pause        Pausieren bzw. fortsetzen (gibt die Tastatur frei)
  tippkraft overview     Alle Bausteine anzeigen und filtern (Mod+Alt+Leertaste)
  tippkraft focus        Namen jedes angeklickten Fensters zeigen (für die Ausschlussliste)
  tippkraft logs         Protokoll für den Support speichern (tippkraft logs --help)
  tippkraft run [--delay MS] [--state DATEI] [--device /dev/input/eventN] [--dry-run]

Notausschalter: linke Strg + linke Alt + Backspace beendet tippkraft sofort.",
        ),
        LaeuftNicht => ("tippkraft is not running", "tippkraft läuft nicht"),
        LaeuftSchon => ("tippkraft is already running", "tippkraft läuft schon"),
        Pausiert => ("paused", "pausiert"),
        Aktiv => ("active", "aktiv"),
        StatusZeile => ("State: {0} · Connection: {1} · Snippets: {2} · Server: {3}", "Zustand: {0} · Verbindung: {1} · Bausteine: {2} · Server: {3}"),
        VerbNichtAngemeldet => ("not connected", "nicht angemeldet"),
        VerbVerbunden => ("connected", "verbunden"),
        VerbOffline => ("offline, retrying", "offline, versuche es weiter"),
        VerbTokenUngueltig => ("token invalid, please reconnect", "Token ungültig, bitte neu anmelden"),
        VerbTarifGrenze => ("plan limit reached: disconnect a device in the settings or get Pro", "Tarifgrenze erreicht: Gerät in den Einstellungen trennen oder Pro buchen"),
        VerbServerNeuer => ("server is newer than tippkraft, please update", "Server neuer als tippkraft, bitte aktualisieren"),
        KurzNichtVerbunden => ("not connected", "nicht verbunden"),
        KurzVerbunden => ("connected", "verbunden"),
        KurzOffline => ("offline", "offline"),
        KurzTokenUngueltig => ("token invalid", "Token ungültig"),
        KurzTarifGrenze => ("plan limit", "Tarifgrenze"),
        KurzServerNeuer => ("server newer, please update", "Server neuer, bitte aktualisieren"),
        TrayAktiv => ("Active", "Aktiv"),
        TrayPausiert => ("Paused", "Pausiert"),
        TrayBausteine => ("{0} snippets", "{0} Bausteine"),
        TrayPausieren => ("Pause", "Pausieren"),
        TrayFortsetzen => ("Resume", "Fortsetzen"),
        TrayUebersicht => ("Show snippets", "Bausteine anzeigen"),
        TrayWebtool => ("Open web app", "Webtool öffnen"),
        TrayAusschliessen => ("Exclude app: {0}…", "App ausschließen: {0}…"),
        TrayAusschliessenAus => ("Exclude app (click into the app first)", "App ausschließen (erst in die App klicken)"),
        TrayUpdate => ("Update available: {0}", "Update verfügbar: {0}"),
        Tastenkuerzel => ("Shortcuts for {0}: add these lines to {1}", "Tastenkürzel für {0}: diese Zeilen in {1} eintragen"),
        KuerzelFrage => ("Set up keyboard shortcuts? Mod+Alt+T pauses, Mod+Alt+Space shows all snippets [Y/n] ", "Tastenkürzel einrichten? Mod+Alt+T pausiert, Mod+Alt+Leertaste zeigt alle Bausteine [J/n] "),
        KuerzelEingerichtet => ("Shortcuts set up: {0}", "Tastenkürzel eingerichtet: {0}"),
        KuerzelBelegt => ("Already in use, left unchanged: {0}", "Schon belegt, nicht geändert: {0}"),
        KuerzelFehler => ("Could not set up the shortcuts automatically ({0}).", "Tastenkürzel ließen sich nicht automatisch einrichten ({0})."),
        TastenDesktop => (
            "Shortcuts for {0}: open {1} and add two custom shortcuts:",
            "Tastenkürzel für {0}: {1} öffnen und zwei eigene Kurzbefehle anlegen:"
        ),
        AusschlussGnome => ("Note: log out and back in once so GNOME loads the \"tippkraft focus\" extension. Until then the exclusion list does not work and tippkraft expands in every window.", "Hinweis: Einmal ab- und wieder anmelden, damit GNOME die Erweiterung \"tippkraft focus\" lädt. Bis dahin wirkt die Ausschlussliste nicht und tippkraft löst in jedem Fenster aus."),
        TrayGnome => (
            "No tray icon? Install and enable the GNOME extension \"AppIndicator and KStatusNotifierItem Support\".",
            "Kein Tray-Symbol? Die GNOME-Erweiterung \"AppIndicator and KStatusNotifierItem Support\" installieren und einschalten."
        ),
        UpdateStatus => ("Update available: {0}. Install with: {1}", "Update verfügbar: {0}. Installieren mit: {1}"),
        UpdatePaket => ("Update available: {0}. Update it with your package manager.", "Update verfügbar: {0}. Mit dem Paketmanager aktualisieren."),
        TrayNeuVerbinden => ("Reconnect …", "Neu verbinden …"),
        TrayKonto => ("Switch account", "Konto wechseln"),
        FokusFehltAblage => ("The window lost focus and the clipboard could not be set, nothing was typed", "Das Fenster hat den Fokus nicht zurückbekommen und die Zwischenablage ging nicht, es wurde nichts getippt"),
        FokusFehlt => ("The window lost focus, text copied to the clipboard instead. Paste it with Ctrl+V.", "Das Fenster hat den Fokus nicht zurückbekommen, Text liegt in der Zwischenablage. Mit Strg+V einfügen."),
        KontoAktivEntfernen => ("This is the active account. Switch to another one first.", "Das ist das aktive Konto. Wechsle zuerst zu einem anderen."),
        KontoKeine => ("Not connected yet: tippkraft connect", "Noch nicht verbunden: tippkraft connect"),
        KontoUnbekannt => ("No such account: {0}. List them with: tippkraft account", "Kein solches Konto: {0}. Liste mit: tippkraft account"),
        KontoGewechselt => ("Switched to {0} ({1} snippets)", "Gewechselt zu {0} ({1} Bausteine)"),
        KontoEntfernt => ("Removed {0} from this computer. To free its device slot, disconnect the device in the web app.", "{0} von diesem Rechner entfernt. Um den Geräteplatz freizugeben, trenne das Gerät im Webtool."),
        KontoHinweis => ("Add another account: tippkraft connect (log in to the other account in the browser first)", "Weiteres Konto: tippkraft connect (vorher im Browser beim anderen Konto anmelden)"),
        KontoZweitesFrei => (
            "Only one free account per computer. To use another account here as well, one of them needs Pro or a company account.",
            "Pro Rechner geht nur ein kostenloses Konto. Für ein weiteres Konto hier braucht eines davon Pro oder ein Firmenkonto."
        ),
        TrayBeenden => ("Quit", "Beenden"),
        BrowserOeffnet => ("Opening your browser. If it does not open, visit:", "Browser öffnet sich. Falls nicht, diese Adresse öffnen:"),
        VerbundenMit => ("Connected to {0}, {1} snippets", "Verbunden mit {0}, {1} Bausteine"),
        VerbindenAbgebrochen => ("Connecting cancelled", "Verbinden abgebrochen"),
        KeineRueckmeldung => ("No response from the browser within 5 minutes", "Keine Rückmeldung vom Browser innerhalb von 5 Minuten"),
        SeiteVerbunden => ("Connected. You can close this window.", "Verbunden. Du kannst dieses Fenster schließen."),
        SeiteAbgebrochen => ("Connecting cancelled. You can close this window.", "Verbinden abgebrochen. Du kannst dieses Fenster schließen."),
        SeiteFehler => ("Connecting failed: {0}", "Verbinden fehlgeschlagen: {0}"),
        SeiteUnbekannt => ("Unknown request.", "Unbekannte Anfrage."),
        TokenWiderrufen => ("Token invalid or revoked", "Token ungültig oder widerrufen"),
        ServerNichtErreichbar => ("Server not reachable: {0}", "Server nicht erreichbar: {0}"),
        BitteHttps => ("Please use https, otherwise the token is sent unencrypted", "Bitte https verwenden, sonst geht der Token unverschlüsselt übers Netz"),
        UrlSchema => ("URL needs http:// or https://", "URL braucht http:// oder https://"),
        Eingerichtet => ("Set up: {0} and tippkraft.service is running.", "Eingerichtet: {0} und tippkraft.service läuft."),
        SchonVerbunden => ("Already connected. Reconnect: “Connect tippkraft” in the app launcher or `tippkraft connect`.", "Schon verbunden. Neu verbinden: „tippkraft verbinden“ im App-Starter oder `tippkraft connect`."),
        LoginWeg => ("`login` no longer exists. Connecting now works through the browser: tippkraft connect", "`login` gibt es nicht mehr. Verbinden geht jetzt über den Browser: tippkraft connect"),
        PopupBaustein => ("Snippet", "Baustein"),
        PopupVorschau => ("Preview", "Vorschau"),
        PopupEinfuegen => ("Insert", "Einfügen"),
        PopupAbbrechen => ("Cancel", "Abbrechen"),
        PopupTasten => ("Enter · Tab · Arrows · Esc", "Enter · Tab · Pfeile · Esc"),
        PopupNichts => ("(nothing)", "(nichts)"),
        PopupPflicht => ("Required", "Pflichtfeld"),
        PopupZahl => ("Please enter a number", "Bitte eine Zahl"),
        PopupEmail => ("Please enter an email address", "Bitte eine E-Mail-Adresse"),
        UebTitel => ("Snippets", "Bausteine"),
        UebAnzahl => ("{0} snippets", "{0} Bausteine"),
        UebVonN => ("{0} of {1}", "{0} von {1}"),
        UebSuchen => ("Search …", "Suchen …"),
        UebKeineTreffer => ("No matches.", "Keine Treffer."),
        UebLeer => ("No snippets yet. Connect tippkraft via `tippkraft connect`.", "Noch keine Bausteine. Verbinde tippkraft über `tippkraft connect`."),
        UebLoestNicht => ("does not trigger", "löst nicht aus"),
        AuslSofort => ("Immediately", "Sofort"),
        AuslLeertaste => ("Space", "Leertaste"),
        AuslEnter => ("Enter", "Enter"),
        AuslTab => ("Tab", "Tab"),
        TrayProtokoll => ("Save log for support…", "Protokoll für den Support speichern…"),
        TrayVorbelegen => ("Prefill prompts", "Abfragen vorbelegen"),
        ProtokollLeer => ("No log available", "Kein Protokoll vorhanden"),
        ProtokollGespeichert => ("Log saved: {0}. Please attach it to an email to support@tippkraft.com.", "Protokoll gespeichert: {0}. Bitte an eine Mail an support@tippkraft.com anhängen."),
        ProtokollFehler => ("Could not save the log: {0}", "Protokoll konnte nicht gespeichert werden: {0}"),
        MailBetreff => ("tippkraft log {0}", "tippkraft Protokoll {0}"),
        MailText => (
            "Please attach the file {0} from your Downloads folder and briefly describe what went wrong:\n\n",
            "Bitte hänge die Datei {0} aus deinem Download-Ordner an und beschreibe kurz, was schiefgelaufen ist:\n\n",
        ),
        LogsHilfe => (
            "tippkraft logs: save the log for support

  tippkraft logs           Save tippkraft-protokoll-<date>.txt in your Downloads folder and show its path
  tippkraft logs --print   Print the same content in the terminal, without a file

The log is in ~/.local/state/tippkraft/ ($XDG_STATE_HOME/tippkraft), at most 5 files of 1 MB each.
It contains events, times and errors: version, desktop, keyboards, when a shortcut fired,
popups, focus changes (app name only), output errors and sync.
It never contains what you type, snippet contents, popup values, the clipboard, window titles,
email addresses or tokens. Snippets appear only as lengths.
The file stays on your computer until you send it. To delete the log, delete the folder.",
            "tippkraft logs: Protokoll für den Support speichern

  tippkraft logs           tippkraft-protokoll-<datum>.txt im Download-Ordner speichern und den Pfad zeigen
  tippkraft logs --print   Denselben Inhalt im Terminal ausgeben, ohne Datei

Das Protokoll liegt in ~/.local/state/tippkraft/ ($XDG_STATE_HOME/tippkraft), höchstens 5 Dateien zu 1 MB.
Es enthält Ereignisse, Zeiten und Fehler: Version, Desktop, Tastaturen, wann ein Kürzel ausgelöst hat,
Popups, Fensterwechsel (nur der App-Name), Ausgabefehler und Sync.
Es enthält nie, was du tippst, Bausteininhalte, Werte aus Popups, die Zwischenablage, Fenstertitel,
E-Mail-Adressen oder Tokens. Bausteine stehen nur als Länge darin.
Die Datei bleibt auf deinem Rechner, bis du sie schickst. Zum Löschen den Ordner löschen.",
        ),
    };
    if s == Sprache::De { de } else { en }
}

/// Text mit eingesetzten Werten {0}, {1}, …
pub fn f(s: Sprache, t: T, werte: &[&dyn std::fmt::Display]) -> String {
    let mut out = text(s, t).to_string();
    for (i, w) in werte.iter().enumerate() {
        out = out.replace(&format!("{{{i}}}"), &w.to_string());
    }
    out
}

/// Kurzform für die aktuelle Sprache
pub fn tr(t: T) -> &'static str {
    text(aktuell(), t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn werte_einsetzen_und_sprache_waehlen() {
        assert_eq!(f(Sprache::De, T::VerbundenMit, &[&"https://x", &3]), "Verbunden mit https://x, 3 Bausteine");
        assert_eq!(f(Sprache::En, T::UebVonN, &[&2, &30]), "2 of 30");
        assert_eq!(Sprache::fuer(Some("de")), Sprache::De);
        assert_eq!(Sprache::fuer(Some("en")), Sprache::En);
    }
}
