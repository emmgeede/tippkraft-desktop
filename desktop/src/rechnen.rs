//! #223: Berechnung und Text anpassen. Spiegel von shared/rechnen.ts, beide prüfen shared/rechnen-faelle.json.
//! `de` steht für die Kontosprache (true = DE, false = EN).

/// Zahl aus einer Eingabe. Beide Trenner: der letzte ist das Dezimalzeichen. Ein Trenner mehrfach: Tausendertrenner.
/// Ein Trenner einmal mit genau 3 Ziffern dahinter: die Sprache entscheidet (DE "1.234" = 1234, EN "1,234" = 1234).
/// Sonst ist , oder . das Dezimalzeichen.
pub fn zahl_lesen(text: &str, de: bool) -> Option<f64> {
    let t = text.trim().replace(' ', "");
    let (vz, z) = match t.strip_prefix(['+', '-']) {
        Some(r) => (&t[..1], r),
        None => ("", t.as_str()),
    };
    if z.is_empty() || !z.chars().all(|c| c.is_ascii_digit() || c == ',' || c == '.') {
        return None;
    }
    let dez = match (z.rfind(','), z.rfind('.')) {
        (Some(k), Some(p)) => Some(if k > p { ',' } else { '.' }),
        (None, None) => None,
        (k, _) => {
            let s = if k.is_some() { ',' } else { '.' };
            let i = z.find(s).unwrap_or_default();
            let tausend = Some(i) != z.rfind(s) || (z.len() - i - 1 == 3 && de == (s == '.'));
            (!tausend).then_some(s)
        }
    };
    let t = match dez {
        Some(d) => z.replace(if d == ',' { '.' } else { ',' }, "").replacen(d, ".", 1),
        None => z.replace([',', '.'], ""),
    };
    let (ganz, nach) = t.split_once('.').unwrap_or((&t, ""));
    if (ganz.is_empty() && nach.is_empty()) || !ganz.chars().chain(nach.chars()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    format!("{vz}{t}").parse::<f64>().ok().filter(|n| n.is_finite())
}

fn name_zeichen(c: char) -> bool {
    c.is_alphabetic() || c.is_numeric() || c == '_'
}

/// Namen der $Variablen in einer Formel, in Reihenfolge, jeder einmal
pub fn variablen(formel: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for (i, _) in formel.match_indices('$') {
        let n: String = formel[i + 1..].chars().take_while(|&c| name_zeichen(c)).collect();
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

struct Leser<'a> {
    z: Vec<char>,
    i: usize,
    werte: &'a dyn Fn(&str) -> Option<String>,
    de: bool,
}

impl Leser<'_> {
    fn leer(&mut self) {
        while matches!(self.z.get(self.i), Some(' ' | '\t')) {
            self.i += 1;
        }
    }
    fn ist(&mut self, c: &[char]) -> Option<char> {
        self.leer();
        let x = *self.z.get(self.i)?;
        c.contains(&x).then(|| {
            self.i += 1;
            x
        })
    }
    fn summe(&mut self) -> Option<f64> {
        let mut a = self.produkt()?;
        while let Some(op) = self.ist(&['+', '-']) {
            let b = self.produkt()?;
            a = if op == '+' { a + b } else { a - b };
        }
        Some(a)
    }
    fn produkt(&mut self) -> Option<f64> {
        let mut a = self.faktor()?;
        while let Some(op) = self.ist(&['*', '/']) {
            let b = self.faktor()?;
            if op == '*' {
                a *= b;
            } else if b == 0.0 {
                return None;
            } else {
                a /= b;
            }
        }
        Some(a)
    }
    fn faktor(&mut self) -> Option<f64> {
        if self.ist(&['-']).is_some() {
            return Some(-self.faktor()?);
        }
        if self.ist(&['(']).is_some() {
            let a = self.summe()?;
            return self.ist(&[')']).map(|_| a);
        }
        let ziffer = |s: &Self, i: usize| s.z.get(i).is_some_and(char::is_ascii_digit);
        if self.ist(&['$']).is_some() {
            let s = self.i;
            while self.z.get(self.i).is_some_and(|&c| name_zeichen(c)) {
                self.i += 1;
            }
            let name: String = self.z[s..self.i].iter().collect();
            return (self.werte)(&name).and_then(|w| zahl_lesen(&w, self.de)).filter(|_| !name.is_empty());
        }
        let s = self.i;
        while ziffer(self, self.i) {
            self.i += 1;
        }
        if self.i == s {
            return None;
        }
        if matches!(self.z.get(self.i), Some(',' | '.')) && ziffer(self, self.i + 1) {
            self.i += 1;
            while ziffer(self, self.i) {
                self.i += 1;
            }
        }
        self.z[s..self.i].iter().collect::<String>().replace(',', ".").parse().ok()
    }
}

/// + - * / ( ), unäres Minus, Zahlen mit , oder . als Dezimalzeichen, $Name aus `werte`. None bei jedem Fehler, auch Division durch 0.
pub fn berechnen(formel: &str, werte: &dyn Fn(&str) -> Option<String>, de: bool) -> Option<f64> {
    let mut l = Leser { z: formel.chars().collect(), i: 0, werte, de };
    let n = l.summe()?;
    l.leer();
    (l.i == l.z.len() && n.is_finite()).then_some(n)
}

/// Stufen `0`–`6` (Nachkommastellen, Standard 2), `auto` (volle Genauigkeit ohne Nullen am Ende), `thousands`. Kaufmännisch gerundet.
pub fn zahl_formatieren(n: f64, stufen: &[&str], de: bool) -> String {
    let (mut stellen, mut auto, mut tausend) = (2usize, false, false);
    for s in stufen.iter().map(|s| s.trim()) {
        match s {
            "0" | "1" | "2" | "3" | "4" | "5" | "6" => (stellen, auto) = (s.parse().unwrap_or(2), false),
            "auto" => auto = true,
            "thousands" => tausend = true,
            _ => {}
        }
    }
    // auto: höchstens 15 gültige Stellen (mehr hält ein double nicht), höchstens 10 Nachkommastellen
    let d = if auto { 15usize.saturating_sub(format!("{:.0}", n.abs().trunc()).len()).min(10) } else { stellen };
    // erst auf 15 gültige Stellen, damit 1.005 * 100 = 100.49999… zu 100.5 wird und kaufmännisch auf 101 geht
    let m = n.abs() * 10f64.powi(d as i32);
    let r = format!("{m:.14e}").parse::<f64>().unwrap_or(m).round();
    let s = format!("{r:.0}");
    let s = format!("{s:0>w$}", w = d + 1);
    let (ganz, nach) = s.split_at(s.len() - d);
    let nach = if auto { nach.trim_end_matches('0') } else { nach };
    let mut g = String::new();
    for (i, c) in ganz.chars().enumerate() {
        if tausend && i > 0 && (ganz.len() - i) % 3 == 0 {
            g.push(if de { '.' } else { ',' });
        }
        g.push(c);
    }
    let vz = if r != 0.0 && n < 0.0 { "-" } else { "" };
    let dz = if nach.is_empty() { "" } else if de { "," } else { "." };
    format!("{vz}{g}{dz}{nach}")
}

/// Stufen `trim`, `upper`, `lower`, `capitalize` (erster Buchstabe groß), `title` (jedes Wort groß, nach Leerzeichen oder Bindestrich), in Reihenfolge
pub fn text_anpassen(text: &str, stufen: &[&str]) -> String {
    let mut t = text.to_string();
    for s in stufen {
        t = match s.trim() {
            "trim" => t.trim().to_string(),
            "upper" => t.to_uppercase(),
            "lower" => t.to_lowercase(),
            "capitalize" => match t.char_indices().find(|(_, c)| c.is_alphabetic()) {
                Some((i, c)) => format!("{}{}{}", &t[..i], c.to_uppercase(), &t[i + c.len_utf8()..]),
                None => t,
            },
            "title" => {
                let mut grenze = true;
                let mut out = String::new();
                for c in t.chars() {
                    if grenze && c.is_alphabetic() {
                        out.extend(c.to_uppercase());
                    } else {
                        out.push(c);
                    }
                    grenze = c.is_whitespace() || c == '-';
                }
                out
            }
            _ => t,
        };
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn faelle() -> serde_json::Value {
        serde_json::from_str(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../shared/rechnen-faelle.json"))).unwrap()
    }
    fn liste(v: &serde_json::Value) -> Vec<&str> {
        v.as_array().unwrap().iter().map(|s| s.as_str().unwrap()).collect()
    }
    fn nahe(a: Option<f64>, b: Option<f64>, was: &str) {
        match (a, b) {
            (Some(a), Some(b)) => assert!((a - b).abs() < 1e-9, "{was}: {a} ≠ {b}"),
            _ => assert_eq!(a, b, "{was}"),
        }
    }

    #[test]
    fn gemeinsame_faelle_ac4() {
        let f = faelle();
        for c in f["zahlLesen"].as_array().unwrap() {
            nahe(zahl_lesen(c["text"].as_str().unwrap(), c["sprache"] == "de"), c["erwartet"].as_f64(), &c.to_string());
        }
        for c in f["berechnen"].as_array().unwrap() {
            let werte = |n: &str| c["werte"][n].as_str().map(String::from);
            nahe(berechnen(c["formel"].as_str().unwrap(), &werte, c["sprache"] == "de"), c["erwartet"].as_f64(), &c.to_string());
        }
        for c in f["zahlFormatieren"].as_array().unwrap() {
            assert_eq!(zahl_formatieren(c["zahl"].as_f64().unwrap(), &liste(&c["stufen"]), c["sprache"] == "de"), c["erwartet"].as_str().unwrap(), "{c}");
        }
        for c in f["textAnpassen"].as_array().unwrap() {
            assert_eq!(text_anpassen(c["text"].as_str().unwrap(), &liste(&c["stufen"])), c["erwartet"].as_str().unwrap(), "{c}");
        }
    }

    #[test]
    fn variablen_der_formel() {
        assert_eq!(variablen("$Menge * $Preis*1,19 + $Menge"), ["Menge", "Preis"]);
    }
}
