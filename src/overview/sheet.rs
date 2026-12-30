//! O que vai anexado ao pedido de um cartão. O app lê planilha (.xlsx), extrato (OFX), CSV e texto
//! aqui no computador e manda só as linhas: o agente nunca recebe acesso às pastas da pessoa.
use roxmltree::{Document, Node};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Maior arquivo que se abre e maior pedaço de uma planilha depois de descomprimido.
const FILE_MAX: u64 = 10 << 20;
const PART_MAX: u64 = 24 << 20;
/// Quantos bytes de texto cabem num pedido, somando os arquivos (o `agy` recebe tudo num argumento só, de no máximo 128 KiB).
const ROOM: usize = 60_000;
const COLUMNS: usize = 60;
/// Lado maior de uma imagem que vai como está.
const SIDE: u32 = 2000;

/// O conteúdo dos anexos de um pedido.
#[derive(Default, Debug)]
pub struct Given {
    /// nome, linhas que vão e quantas o arquivo tem
    pub texts: Vec<(String, String, usize)>,
    pub pictures: Vec<PathBuf>,
    pub pdfs: Vec<PathBuf>,
}

pub fn is_pdf(path: &Path) -> bool {
    ext(path) == "pdf"
}

fn ext(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

pub fn name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Os caminhos, se o texto é só uma lista de arquivos que existem.
pub fn paths(text: &str) -> Vec<PathBuf> {
    let all = text.trim().lines().map(|l| {
        let l = l.trim().trim_matches(['"', '\'']);
        let path = l.strip_prefix("file://").map_or(PathBuf::from(l), |l| PathBuf::from(l.replace("%20", " ")));
        (path.is_absolute() && path.is_file()).then_some(path)
    });
    all.collect::<Option<Vec<_>>>().unwrap_or_default()
}

pub fn gather(files: &[PathBuf]) -> Result<Given, String> {
    let mut given = Given::default();
    let mut whole = vec![];
    for path in files {
        if crate::attach::is_picture(path) {
            given.pictures.push(path.clone());
        } else if is_pdf(path) {
            size(path)?;
            given.pdfs.push(path.clone());
        } else {
            whole.push((name(path), read(path)?));
        }
    }
    // os pequenos vão inteiros; o que sobra é dos grandes
    let mut order: Vec<usize> = (0..whole.len()).collect();
    order.sort_by_key(|i| whole[*i].1.len());
    let (mut room, mut shares) = (ROOM, vec![0; whole.len()]);
    for (n, i) in order.iter().enumerate() {
        shares[*i] = whole[*i].1.len().min(room / (order.len() - n));
        room -= shares[*i];
    }
    given.texts = whole.into_iter().zip(shares).map(|((name, text), share)| (name, cut(&text, share).into(), text.lines().count())).collect();
    Ok(given)
}

/// O começo do texto, até a última linha que cabe inteira.
fn cut(text: &str, most: usize) -> &str {
    if text.len() <= most {
        return text;
    }
    let end = text.floor_char_boundary(most);
    &text[..text[..end].rfind('\n').unwrap_or(end)]
}

impl Given {
    /// O aviso de que um arquivo não coube inteiro.
    pub fn short(&self) -> Option<String> {
        let (name, text, all) = self.texts.iter().find(|(_, text, all)| text.lines().count() < *all)?;
        Some(format!("Only the first {} of {all} lines of {} fit.", text.lines().count(), crate::ds::cut(name, 28)))
    }
}

fn size(path: &Path) -> Result<(), String> {
    let m = path.metadata().map_err(|e| format!("Couldn't open {}. {e}", name(path)))?;
    match () {
        _ if !m.is_file() => Err("Only files can be attached, not folders.".into()),
        _ if m.len() > FILE_MAX => Err(format!("{} is over 10 MB.", name(path))),
        _ => Ok(()),
    }
}

/// O texto de um arquivo, em linhas.
pub fn read(path: &Path) -> Result<String, String> {
    size(path)?;
    let name = name(path);
    if matches!(ext(path).as_str(), "xls" | "xlsb" | "ods" | "numbers") {
        return Err(format!("Melven can't read {name}. Save it as .xlsx or CSV and attach it again."));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("Couldn't open {name}. {e}"))?;
    let text = match ext(path).as_str() {
        "xlsx" | "xlsm" => book(&bytes).ok_or_else(|| format!("Couldn't read the spreadsheet {name}. Try saving it again as .xlsx or CSV."))?,
        _ if bytes.contains(&0) => return Err(format!("Melven can't read {name}. Attach a spreadsheet (.xlsx), CSV, OFX, text or an image.")),
        "ofx" => statement(&plain(bytes)).ok_or_else(|| format!("Couldn't find any transaction in {name}."))?,
        _ => plain(bytes),
    };
    if text.trim().is_empty() { Err(format!("{name} is empty.")) } else { Ok(text) }
}

/// UTF-8 ou, nos arquivos dos bancos, Windows-1252 (os poucos sinais que diferem do Latin-1 não mudam a leitura).
fn plain(bytes: Vec<u8>) -> String {
    let text = String::from_utf8(bytes).unwrap_or_else(|e| e.into_bytes().into_iter().map(char::from).collect());
    text.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n")
}

/// Um extrato OFX como linhas de data, valor e descrição. Banco, agência e conta ficam de fora.
fn statement(text: &str) -> Option<String> {
    let day = |v: &str| v.get(..8).filter(|v| v.bytes().all(|b| b.is_ascii_digit())).map_or(String::new(), |v| format!("{}-{}-{}", &v[..4], &v[4..6], &v[6..]));
    let clear = |v: &str| v.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::from("date\tamount\tdescription\n");
    let (mut date, mut amount, mut about, mut some) = (String::new(), String::new(), vec![], false);
    let mut balance = String::new();
    for piece in text.split('<') {
        let Some((tag, value)) = piece.split_once('>') else { continue };
        let value = clear(value);
        match tag.trim().to_ascii_uppercase().as_str() {
            "STMTTRN" => (date, amount, about) = Default::default(),
            "DTPOSTED" => date = day(&value),
            "TRNAMT" => amount = value,
            "NAME" | "MEMO" if !value.is_empty() && !about.contains(&value) => about.push(value),
            "/STMTTRN" => {
                out += &format!("{date}\t{amount}\t{}\n", about.join(" "));
                some = true;
            }
            "BALAMT" if balance.is_empty() => balance = value,
            _ => {}
        }
    }
    if !balance.is_empty() {
        out += &format!("balance\t{balance}\n");
    }
    some.then_some(out)
}

/// Um arquivo de dentro do .xlsx, que é um zip.
fn part(zip: &[u8], want: &str) -> Option<String> {
    let two = |at: usize| Some(u16::from_le_bytes(zip.get(at..at + 2)?.try_into().ok()?) as usize);
    let four = |at: usize| Some(u32::from_le_bytes(zip.get(at..at + 4)?.try_into().ok()?) as usize);
    // o índice fica no fim, antes de um comentário de até 64 KiB
    let from = zip.len().saturating_sub(65_557);
    let end = from + zip[from..].windows(4).rposition(|w| w == b"PK\x05\x06")?;
    let (count, mut at) = (two(end + 10)?, four(end + 16)?);
    for _ in 0..count {
        if zip.get(at..at + 4)? != b"PK\x01\x02" {
            return None;
        }
        let (how, packed, long) = (two(at + 10)?, four(at + 20)?, two(at + 28)?);
        let local = four(at + 42)?;
        if zip.get(at + 46..at + 46 + long)?.eq_ignore_ascii_case(want.as_bytes()) {
            let start = local + 30 + two(local + 26)? + two(local + 28)?;
            let data = zip.get(start..start.checked_add(packed)?)?;
            let mut text = vec![];
            match how {
                0 => text = data.to_vec(),
                8 => {
                    flate2::read::DeflateDecoder::new(data).take(PART_MAX + 1).read_to_end(&mut text).ok()?;
                }
                _ => return None,
            }
            return (text.len() as u64 <= PART_MAX).then(|| String::from_utf8(text).ok()).flatten();
        }
        at += 46 + long + two(at + 30)? + two(at + 32)?;
    }
    None
}

fn tags<'a, 'i: 'a>(of: Node<'a, 'i>, tag: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    of.descendants().filter(move |n| n.tag_name().name() == tag)
}

/// O atributo pelo nome, com ou sem prefixo ("r:id").
fn attr<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == name).map(|a| a.value())
}

/// O texto de uma casa, sem a pronúncia que o Excel guarda junto em japonês.
fn words(n: Node) -> String {
    let text: String = tags(n, "t").filter(|t| !t.ancestors().any(|a| a.tag_name().name() == "rPh")).filter_map(|t| t.text()).collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Look {
    Number,
    Percent,
    Date,
}

/// Como um formato do Excel mostra o número. O que está entre aspas ou colchetes não conta.
fn look(id: usize, code: Option<&str>) -> Look {
    let Some(code) = code else {
        return match id {
            9 | 10 => Look::Percent,
            14..=22 | 45..=47 => Look::Date,
            _ => Look::Number,
        };
    };
    let (mut inside, mut bare) = (None, String::new());
    let mut all = code.chars();
    while let Some(c) = all.next() {
        match inside {
            Some(end) if c == end => inside = None,
            Some(_) => {}
            None if c == '"' => inside = Some('"'),
            None if c == '[' => inside = Some(']'),
            None if c == '\\' || c == '_' || c == '*' => _ = all.next(),
            None => bare.push(c.to_ascii_lowercase()),
        }
    }
    match () {
        _ if bare.contains("general") => Look::Number,
        _ if bare.contains(['d', 'y', 'h']) || bare.contains("mm") => Look::Date,
        _ if bare.contains('%') => Look::Percent,
        _ => Look::Number,
    }
}

fn looks(zip: &[u8]) -> Vec<Look> {
    let Some(text) = part(zip, "xl/styles.xml") else { return vec![] };
    let Ok(doc) = Document::parse(&text) else { return vec![] };
    let codes: Vec<(usize, &str)> = tags(doc.root(), "numFmt").filter_map(|n| Some((attr(n, "numFmtId")?.parse().ok()?, attr(n, "formatCode")?))).collect();
    let Some(cells) = tags(doc.root(), "cellXfs").next() else { return vec![] };
    let id = |n: Node| attr(n, "numFmtId").and_then(|v| v.parse().ok()).unwrap_or(0);
    tags(cells, "xf").map(|n| look(id(n), codes.iter().find(|c| c.0 == id(n)).map(|c| c.1))).collect()
}

/// "2026-12-29" de um número de dias do Excel, com a hora se houver.
fn date(v: f64, mac: bool) -> Option<String> {
    let v = v + if mac { 1462. } else { 0. };
    if !(1. ..2_958_466.).contains(&v) {
        return None;
    }
    let minutes = (v.fract() * 1440.).round() as i64;
    // dias desde 1970 e, deles, o calendário (algoritmo de Howard Hinnant)
    let z = v.trunc() as i64 - 25_569 + 719_468 + minutes / 1440;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    let clock = minutes % 1440;
    Some(if clock == 0 { format!("{y}-{m:02}-{d:02}") } else { format!("{y}-{m:02}-{d:02} {:02}:{:02}", clock / 60, clock % 60) })
}

/// O número sem a sujeira das contas do computador: 41.570000000000002 é 41.57.
fn tidy(v: f64) -> String {
    let t = format!("{v:.8}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    if t == "-0" { "0".into() } else { t.into() }
}

/// "BC12" está na coluna 54.
fn column(at: &str) -> Option<usize> {
    let n = at.bytes().take_while(u8::is_ascii_alphabetic).take(4).fold(0, |n, b| n * 26 + (b.to_ascii_uppercase() - b'A') as usize + 1);
    n.checked_sub(1)
}

/// Todas as abas de uma planilha, uma linha por linha, com as casas separadas por tabulação.
fn book(zip: &[u8]) -> Option<String> {
    let main = part(zip, "xl/workbook.xml")?;
    let main = Document::parse(&main).ok()?;
    let mac = tags(main.root(), "workbookPr").any(|n| matches!(attr(n, "date1904"), Some("1" | "true")));
    let links = part(zip, "xl/_rels/workbook.xml.rels")?;
    let links = Document::parse(&links).ok()?;
    let shared = part(zip, "xl/sharedStrings.xml");
    let shared = shared.as_deref().and_then(|t| Document::parse(t).ok());
    let shared: Vec<String> = shared.iter().flat_map(|d| tags(d.root(), "si").map(words)).collect();
    let looks = looks(zip);
    let mut out = String::new();
    for sheet in tags(main.root(), "sheet") {
        let id = attr(sheet, "id")?;
        let Some(target) = tags(links.root(), "Relationship").find(|r| attr(*r, "Id") == Some(id)).and_then(|r| attr(r, "Target")) else { continue };
        let path = target.strip_prefix('/').map_or_else(|| format!("xl/{target}"), String::from);
        // uma aba só de gráfico não tem casas
        if !path.contains("worksheets/") {
            continue;
        }
        let text = part(zip, &path)?;
        let doc = Document::parse(&text).ok()?;
        out += &format!("Sheet: {}\n", attr(sheet, "name").unwrap_or(""));
        for row in tags(doc.root(), "row") {
            let mut cells: Vec<String> = vec![];
            for c in row.children().filter(|n| n.tag_name().name() == "c") {
                let at = attr(c, "r").and_then(column).unwrap_or(cells.len());
                if at >= COLUMNS || at < cells.len() {
                    continue;
                }
                cells.resize(at, String::new());
                let v = tags(c, "v").next().and_then(|v| v.text()).unwrap_or("").trim();
                cells.push(match attr(c, "t") {
                    Some("s") => v.parse::<usize>().ok().and_then(|i| shared.get(i)).cloned().unwrap_or_default(),
                    Some("inlineStr") => words(c),
                    Some("b") => if v == "1" { "yes" } else { "no" }.into(),
                    Some("str" | "e" | "d") => v.split_whitespace().collect::<Vec<_>>().join(" "),
                    _ => {
                        let look = attr(c, "s").and_then(|s| s.parse::<usize>().ok()).and_then(|s| looks.get(s)).copied().unwrap_or(Look::Number);
                        match v.parse::<f64>() {
                            Ok(n) if look == Look::Date => date(n, mac).unwrap_or_else(|| tidy(n)),
                            Ok(n) if look == Look::Percent => format!("{}%", tidy(n * 100.)),
                            Ok(n) => tidy(n),
                            Err(_) => v.into(),
                        }
                    }
                });
            }
            let line = cells.join("\t");
            if !line.trim().is_empty() {
                out += line.trim_end();
                out.push('\n');
            }
        }
    }
    Some(out)
}

/// A imagem na pasta do pedido. As grandes vão menores, no tamanho que os modelos enxergam.
pub fn picture(from: &Path, dir: &Path, n: usize) -> Result<PathBuf, String> {
    let odd = || format!("Couldn't open {} as an image.", name(from));
    let bytes = std::fs::read(from).map_err(|_| odd())?;
    let known = image::guess_format(&bytes).map_err(|_| odd())?;
    let pic = crate::picture::open(from).map_err(|_| odd())?;
    if pic.width().max(pic.height()) <= SIDE && bytes.len() < 3 << 20 {
        let to = dir.join(format!("picture-{n}.{}", known.extensions_str()[0]));
        return std::fs::write(&to, bytes).map(|_| to).map_err(|_| odd());
    }
    let small = if pic.width().max(pic.height()) > SIDE { pic.resize(SIDE, SIDE, image::imageops::FilterType::Triangle) } else { pic };
    let to = dir.join(format!("picture-{n}.jpg"));
    small.to_rgb8().save(&to).map(|_| to).map_err(|_| odd())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Write;

    /// Um zip mínimo, com cada parte comprimida.
    fn zip(parts: &[(&str, &str)]) -> Vec<u8> {
        let (mut out, mut index) = (vec![], vec![]);
        for (name, text) in parts {
            let mut z = flate2::write::DeflateEncoder::new(vec![], flate2::Compression::default());
            z.write_all(text.as_bytes()).unwrap();
            let data = z.finish().unwrap();
            let at = out.len() as u32;
            let mut sizes = vec![];
            sizes.extend(8u16.to_le_bytes());
            sizes.extend([0; 8]);
            sizes.extend((data.len() as u32).to_le_bytes());
            sizes.extend((text.len() as u32).to_le_bytes());
            sizes.extend((name.len() as u16).to_le_bytes());
            sizes.extend([0; 2]);
            out.extend(b"PK\x03\x04\x14\0\0\0");
            out.extend(&sizes);
            out.extend(name.as_bytes());
            out.extend(data);
            index.extend(b"PK\x01\x02\x14\0\x14\0\0\0");
            index.extend(&sizes);
            index.extend([0; 10]);
            index.extend(at.to_le_bytes());
            index.extend(name.as_bytes());
        }
        let (n, at, long) = (parts.len() as u16, out.len() as u32, index.len() as u32);
        out.extend(index);
        out.extend(b"PK\x05\x06\0\0\0\0");
        out.extend([n.to_le_bytes(), n.to_le_bytes()].concat());
        out.extend(long.to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend([0; 2]);
        out
    }

    /// Uma posição de mentira, no feitio da que a B3 entrega.
    pub fn position() -> Vec<u8> {
        zip(&[
            ("xl/workbook.xml", r#"<workbook xmlns:r="r"><sheets><sheet name="Acoes" sheetId="1" r:id="a"/><sheet name="Fundos" sheetId="2" r:id="b"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="a" Target="worksheets/sheet1.xml"/><Relationship Id="b" Target="/xl/worksheets/sheet2.xml"/></Relationships>"#),
            ("xl/sharedStrings.xml", "<sst><si><t>Produto</t></si><si><r><t>PETR4 </t></r><r><t>- PETROBRAS</t></r><rPh><t>x</t></rPh></si></sst>"),
            ("xl/styles.xml", r#"<styleSheet><numFmts><numFmt numFmtId="170" formatCode="dd/mm/yyyy"/><numFmt numFmtId="171" formatCode="&quot;dia&quot; #,##0.00"/></numFmts><cellStyleXfs><xf numFmtId="14"/></cellStyleXfs><cellXfs><xf numFmtId="0"/><xf numFmtId="170"/><xf numFmtId="10"/><xf numFmtId="171"/></cellXfs></styleSheet>"#),
            ("xl/worksheets/sheet1.xml", r#"<worksheet><sheetData><row><c r="A1" t="s"><v>0</v></c><c r="B1" t="inlineStr"><is><t>Quantidade</t></is></c><c r="D1" t="str"><v>Preço</v></c></row><row/><row><c r="A3" t="s"><v>1</v></c><c r="B3"><v>137</v></c><c r="D3" s="3"><v>41.570000000000002</v></c><c r="E3" s="1"><v>46385</v></c><c r="F3" s="2"><v>5.2299999999999999E-2</v></c></row></sheetData></worksheet>"#),
            ("xl/worksheets/sheet2.xml", r#"<worksheet><sheetData><row><c t="inlineStr"><is><t>HGLG11</t></is></c><c><v>12</v></c></row></sheetData></worksheet>"#),
        ])
    }

    #[test]
    fn a_spreadsheet_becomes_lines() {
        let text = book(&position()).unwrap();
        assert_eq!(text, "Sheet: Acoes\nProduto\tQuantidade\t\tPreço\nPETR4 - PETROBRAS\t137\t\t41.57\t2026-12-29\t5.23%\nSheet: Fundos\nHGLG11\t12\n");
        // um arquivo cortado ou estragado não derruba o app
        let all = position();
        for n in 0..all.len() {
            let _ = book(&all[..n]);
            let mut bad = all.clone();
            bad[n] ^= 0xff;
            let _ = book(&bad);
        }
    }

    #[test]
    fn dates_and_formats_are_read_like_excel() {
        assert_eq!(date(45_351., false).unwrap(), "2024-02-29");
        assert_eq!(date(45_351.75, false).unwrap(), "2024-02-29 18:00");
        assert_eq!(date(43_889., true).unwrap(), "2024-02-29");
        assert_eq!(look(171, Some(r#""R$" #,##0.00;[Red]-0"#)), Look::Number);
        assert_eq!((look(0, Some("0.0%")), look(14, None), look(170, Some("mmm/yy"))), (Look::Percent, Look::Date, Look::Date));
        assert_eq!((column("A1"), column("BB2"), column("12")), (Some(0), Some(53), None));
    }

    #[test]
    fn a_statement_leaves_the_account_out() {
        let text = "OFXHEADER:100\n<OFX><BANKACCTFROM><BANKID>341<ACCTID>99887-6</BANKACCTFROM><STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261203120000[-3:BRT]<TRNAMT>-54.90<FITID>1<MEMO>MERCADO  A&amp;B</STMTTRN>\n<STMTTRN>\n<DTPOSTED>20261205\n<TRNAMT>3000.00\n<NAME>SALARIO\n</STMTTRN><LEDGERBAL><BALAMT>812.10</LEDGERBAL></OFX>";
        let out = statement(text).unwrap();
        assert_eq!(out, "date\tamount\tdescription\n2026-12-03\t-54.90\tMERCADO A&B\n2026-12-05\t3000.00\tSALARIO\nbalance\t812.10\n");
        assert_eq!(statement("<OFX></OFX>"), None);
    }

    #[test]
    fn long_files_are_cut_at_a_line_and_say_so() {
        let dir = tempfile::tempdir().unwrap();
        let (big, small, old) = (dir.path().join("big.csv"), dir.path().join("small.csv"), dir.path().join("a.xls"));
        std::fs::write(&big, "2026-12-01;compra;10,00\n".repeat(9000)).unwrap();
        std::fs::write(&small, b"descri\xe7\xe3o;1\r\nb;2\r\n").unwrap();
        std::fs::write(&old, [0, 1]).unwrap();
        let given = gather(&[big.clone(), small.clone()]).unwrap();
        assert_eq!(given.texts[1], ("small.csv".into(), "descrição;1\nb;2\n".into(), 2));
        assert!(given.texts[0].1.len() + given.texts[1].1.len() <= ROOM && given.texts[0].1.ends_with("10,00"));
        assert!(given.short().unwrap().contains("of 9000 lines of big.csv"));
        assert!(gather(&[old]).unwrap_err().contains("Save it as .xlsx"));
        assert_eq!(paths(&format!("{}\n\"{}\"", big.display(), small.display())), [big.clone(), small]);
        assert!(paths(&format!("veja {}", big.display())).is_empty() && paths("oi").is_empty());
    }

    /// Só o tamanho do que se leu, sem mostrar nada: `ARQUIVO=… cargo test a_real_sheet -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn a_real_sheet() {
        let path = PathBuf::from(std::env::var("ARQUIVO").unwrap());
        let text = read(&path).unwrap();
        let wide = text.lines().map(|l| l.split('\t').count()).max().unwrap();
        println!("{} lines, {} sheets, up to {wide} columns, {} bytes", text.lines().count(), text.lines().filter(|l| l.starts_with("Sheet: ")).count(), text.len());
    }
}
