// #223: Berechnung und Text anpassen. Reines TS ohne Abhängigkeiten, genutzt von Browser-Erweiterung und Webtool.
// Spiegel in desktop/src/rechnen.rs; beide prüfen shared/rechnen-faelle.json.

export type Sprache = 'de' | 'en';

/**
 * Zahl aus einer Eingabe. Beide Trenner: der letzte ist das Dezimalzeichen.
 * Ein Trenner mehrfach: Tausendertrenner. Ein Trenner einmal mit genau 3 Ziffern dahinter: die Sprache entscheidet
 * (DE "1.234" = 1234, EN "1,234" = 1234). Sonst ist , oder . das Dezimalzeichen.
 */
export function zahlLesen(text: string, sprache: Sprache): number | null {
  const m = /^([+-]?)([\d.,]+)$/.exec(text.trim().replaceAll(' ', ''));
  if (!m) return null;
  const z = m[2];
  const [k, p] = [z.lastIndexOf(','), z.lastIndexOf('.')];
  let dez: string | null = null;
  if (k !== -1 && p !== -1) dez = k > p ? ',' : '.';
  else if (k !== -1 || p !== -1) {
    const s = k !== -1 ? ',' : '.';
    const i = z.indexOf(s);
    const tausend = i !== z.lastIndexOf(s) || (z.length - i - 1 === 3 && (sprache === 'de') === (s === '.'));
    if (!tausend) dez = s;
  }
  const t = dez ? z.replaceAll(dez === ',' ? '.' : ',', '').replace(dez, '.') : z.replaceAll(/[.,]/g, '');
  if (!/^(\d+\.?\d*|\.\d+)$/.test(t)) return null;
  const n = Number(m[1] + t);
  return Number.isFinite(n) ? n : null;
}

const NAME = /[\p{Alphabetic}\p{N}_]/u;

/** Namen der $Variablen in einer Formel, in Reihenfolge, jeder einmal */
export function variablen(formel: string): string[] {
  const out: string[] = [];
  for (const m of formel.matchAll(/\$([\p{Alphabetic}\p{N}_]+)/gu)) if (!out.includes(m[1])) out.push(m[1]);
  return out;
}

/** + - * / ( ), unäres Minus, Zahlen mit , oder . als Dezimalzeichen, $Name aus `werte`. null bei jedem Fehler, auch Division durch 0. */
export function berechnen(formel: string, werte: Record<string, string>, sprache: Sprache): number | null {
  const z = [...formel];
  let i = 0;
  const leer = () => {
    while (z[i] === ' ' || z[i] === '\t') i++;
  };
  const fehler = new Error();
  const summe = (): number => {
    let a = produkt();
    for (leer(); z[i] === '+' || z[i] === '-'; leer()) a = z[i++] === '+' ? a + produkt() : a - produkt();
    return a;
  };
  const produkt = (): number => {
    let a = faktor();
    for (leer(); z[i] === '*' || z[i] === '/'; leer()) {
      if (z[i++] === '*') a *= faktor();
      else {
        const b = faktor();
        if (b === 0) throw fehler;
        a /= b;
      }
    }
    return a;
  };
  const faktor = (): number => {
    leer();
    const c = z[i];
    if (c === '-') return i++, -faktor();
    if (c === '(') {
      i++;
      const a = summe();
      leer();
      if (z[i++] !== ')') throw fehler;
      return a;
    }
    if (c === '$') {
      const s = ++i;
      while (i < z.length && NAME.test(z[i])) i++;
      const w = zahlLesen(werte[z.slice(s, i).join('')] ?? '', sprache);
      if (i === s || w === null) throw fehler;
      return w;
    }
    const s = i;
    while (/[0-9]/.test(z[i] ?? '')) i++;
    if (i === s) throw fehler;
    if ((z[i] === ',' || z[i] === '.') && /[0-9]/.test(z[i + 1] ?? '')) for (i++; /[0-9]/.test(z[i] ?? ''); ) i++;
    return Number(z.slice(s, i).join('').replace(',', '.'));
  };
  try {
    const n = summe();
    leer();
    return i === z.length && Number.isFinite(n) ? n : null;
  } catch {
    return null;
  }
}

/** Stufen `0`–`6` (Nachkommastellen, Standard 2), `auto` (volle Genauigkeit ohne Nullen am Ende), `thousands`. Kaufmännisch gerundet. */
export function zahlFormatieren(n: number, stufen: string[], sprache: Sprache): string {
  let [stellen, auto, tausend] = [2, false, false];
  for (const s of stufen.map((s) => s.trim())) {
    if (/^[0-6]$/.test(s)) [stellen, auto] = [Number(s), false];
    else if (s === 'auto') auto = true;
    else if (s === 'thousands') tausend = true;
  }
  // auto: höchstens 15 gültige Stellen (mehr hält ein double nicht), höchstens 10 Nachkommastellen
  const d = auto ? Math.max(0, Math.min(10, 15 - Math.trunc(Math.abs(n)).toFixed(0).length)) : stellen;
  // erst auf 15 gültige Stellen, damit 1.005 * 100 = 100.49999… zu 100.5 wird und kaufmännisch auf 101 geht
  const r = Math.round(Number((Math.abs(n) * 10 ** d).toPrecision(15)));
  const s = r.toFixed(0).padStart(d + 1, '0');
  let [ganz, nach] = [s.slice(0, s.length - d), s.slice(s.length - d)];
  if (auto) nach = nach.replace(/0+$/, '');
  if (tausend) ganz = ganz.replace(/\B(?=(\d{3})+$)/g, sprache === 'de' ? '.' : ',');
  return (r && n < 0 ? '-' : '') + ganz + (nach ? (sprache === 'de' ? ',' : '.') + nach : '');
}

/** Stufen `trim`, `upper`, `lower`, `capitalize` (erster Buchstabe groß), `title` (jedes Wort groß, nach Leerzeichen oder Bindestrich), in Reihenfolge */
export function textAnpassen(text: string, stufen: string[]): string {
  return stufen.reduce((t, s) => {
    switch (s.trim()) {
      case 'trim':
        return t.trim();
      case 'upper':
        return t.toUpperCase();
      case 'lower':
        return t.toLowerCase();
      case 'capitalize':
        return t.replace(/\p{Alphabetic}/u, (c) => c.toUpperCase());
      case 'title':
        return t.replace(/(^|[\s-])(\p{Alphabetic})/gu, (_, a: string, c: string) => a + c.toUpperCase());
      default:
        return t;
    }
  }, text);
}
