//! A receita de um cartão do Overview: o que o agente devolve, a conferência dela e as contas.
//! O agente nunca manda código, cor ou medida: só peças daqui, com os dados em tabelas.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Recipe {
    pub title: String,
    /// "small", "medium" ou "large": um, dois ou três terços da página
    pub size: String,
    /// um de `ICONS`, ao lado do título
    pub icon: String,
    /// a cor do cartão, uma de `TONES`
    pub color: String,
    /// uma luz suave dessa cor, atrás do título
    pub glow: bool,
    /// a luz também no tema claro, que sem pedido fica liso
    pub glow_light: bool,
    /// a força da luz, em %; 0 é a de sempre
    pub glow_strength: f64,
    pub tables: Vec<Table>,
    pub blocks: Vec<Block>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Table {
    pub id: String,
    pub label: String,
    pub columns: Vec<Column>,
    /// a primeira casa é o nome da linha
    pub rows: Vec<Vec<String>>,
    /// as linhas que têm preço para buscar
    pub assets: Vec<Asset>,
    /// o último preço de cada um, por `Asset::key`; o agente não vê
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub quotes: BTreeMap<String, Quote>,
}

/// De onde vem o preço de uma linha.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Asset {
    /// o nome da linha
    pub row: String,
    /// "currency", "stock" ou "web"
    pub from: String,
    /// "USD-BRL", "PETR4" ou, na internet, o que procurar
    pub symbol: String,
}

impl Asset {
    pub fn key(&self) -> String {
        format!("{}:{}", self.from, self.symbol)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Quote {
    pub price: Option<f64>,
    /// a variação do dia, em %
    pub change: Option<f64>,
    /// a hora do dado, não a da busca
    pub at: f64,
    /// a página em que o agente achou
    pub page: String,
    /// por que a última busca não deu certo; o preço de antes continua
    pub fault: String,
    /// até um ano: dia e preço
    pub days: Vec<(String, f64)>,
}

impl Quote {
    /// Os dias do último mês.
    pub fn month(&self) -> &[(String, f64)] {
        let day = |d: &(String, f64)| super::curve::day_of(&d.0);
        let Some(last) = self.days.last().and_then(day) else { return &[] };
        let from = self.days.iter().position(|d| day(d).is_some_and(|x| last - x <= 31)).unwrap_or(0);
        &self.days[from..]
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Column {
    pub id: String,
    pub label: String,
    pub unit: String,
    /// vazia, ou uma conta com as outras colunas da linha
    pub formula: String,
    /// "price" ou "change": o app preenche nas linhas de `assets`
    pub live: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Block {
    pub kind: String,
    pub label: String,
    pub value: String,
    pub goal: String,
    pub unit: String,
    pub table: String,
    pub x: String,
    pub y: Vec<String>,
    pub agents: Vec<String>,
    pub tone: String,
    /// na lista, uma linhazinha do último mês em cada linha
    pub trend: bool,
    /// divide a linha com a peça ao lado
    pub half: bool,
    /// a cor em que o degradê termina, uma de `TONES`; "plain" é uma cor só
    pub fade: String,
    /// o degradê: vazio (só na linha e só no tema escuro), "on" (nos dois temas) ou "off"
    pub shade: String,
    /// a espessura da linha, em px; 0 é a de sempre
    pub stroke: f64,
    /// a força do degradê embaixo da linha, em %; 0 é a de sempre
    pub strength: f64,
    /// a altura do gráfico, em px; 0 é a de sempre
    pub tall: f64,
    /// o período da curva, um de `SPANS`
    pub span: String,
}

/// "none" deixa o app escolher.
const SPANS: [&str; 5] = [NONE, "2w", "3m", "1y", "all"];

pub const SIZES: [&str; 3] = ["small", "medium", "large"];
const KINDS: [&str; 14] = ["number", "change", "ring", "donut", "curve", "line", "history", "bars", "columns", "flow", "list", "text", "usage", "now"];
pub const TONES: [&str; 9] = ["plain", "red", "orange", "yellow", "green", "cyan", "blue", "purple", "pink"];
const SHADES: [&str; 3] = ["auto", "on", "off"];
pub const ICONS: [&str; 24] = [
    "agents", "bolt", "book", "calendar", "car", "cart", "chartbar", "chat", "clock", "folder", "food", "gift", "globe", "heart", "home", "moon", "money", "plane", "star", "sun",
    "target", "trenddown", "trendup", "wallet",
];
const NONE: &str = "none";
const LIVE: [&str; 3] = [NONE, "price", "change"];
const FROM: [&str; 3] = ["currency", "stock", "web"];
/// Quantos preços um cartão busca.
const ASSETS: usize = 12;
const AGENTS: [&str; 3] = ["claude", "codex", "gemini"];
/// No lugar de um número que a pessoa digitou, no que vai para o agente.
const HIDDEN: &str = "*";

/// O formato fixo da resposta. Todo campo é obrigatório: o Codex só aceita assim.
pub fn schema() -> Value {
    let s = || json!({"type": "string"});
    let list = |of: Value| json!({"type": "array", "items": of});
    let one = |of: &[&str]| json!({"type": "string", "enum": of});
    let obj = |fields: Vec<(&str, Value)>| {
        let names: Vec<_> = fields.iter().map(|f| f.0).collect();
        let props: serde_json::Map<_, _> = fields.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        json!({"type": "object", "properties": props, "required": names, "additionalProperties": false})
    };
    let column = obj(vec![("id", s()), ("label", s()), ("unit", s()), ("formula", s()), ("live", one(&LIVE))]);
    let asset = obj(vec![("row", s()), ("from", one(&FROM)), ("symbol", s())]);
    let yes = || json!({"type": "boolean"});
    let n = || json!({"type": "number"});
    let table = obj(vec![("id", s()), ("label", s()), ("columns", list(column)), ("rows", list(list(s()))), ("assets", list(asset))]);
    let block = obj(vec![
        ("kind", one(&KINDS)),
        ("label", s()),
        ("value", s()),
        ("goal", s()),
        ("unit", s()),
        ("table", s()),
        ("x", s()),
        ("y", list(s())),
        ("agents", list(one(&AGENTS))),
        ("tone", one(&TONES)),
        ("fade", one(&TONES)),
        ("shade", one(&SHADES)),
        ("stroke", n()),
        ("strength", n()),
        ("tall", n()),
        ("trend", yes()),
        ("half", yes()),
        ("span", one(&SPANS)),
    ]);
    let icons: Vec<&str> = [NONE].into_iter().chain(ICONS).collect();
    let card = obj(vec![("title", s()), ("size", one(&SIZES)), ("icon", one(&icons)), ("color", one(&TONES)), ("glow", yes()), ("glow_light", yes()), ("glow_strength", n()), ("tables", list(table)), ("blocks", list(block))]);
    obj(vec![("reply", s()), ("make", yes()), ("card", card)])
}

/// Um número escrito só como número. Datas, nomes e casas vazias não são.
pub fn number(s: &str) -> Option<f64> {
    s.trim().parse().ok().filter(|v: &f64| v.is_finite())
}

/// O que a pessoa digita: "1.234,5", "1,234.5", "R$ 12,50". Vira "1234.5"; o que não for número fica como está.
pub fn typed(s: &str) -> String {
    let t: String = s.trim().trim_start_matches("R$").trim_start_matches("US$").trim_start_matches(['$', '€', '£']).trim_end_matches('%').chars().filter(|c| !c.is_whitespace()).collect();
    if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit() || ".,-+".contains(c)) {
        return s.trim().into();
    }
    let (dot, comma) = (t.rfind('.'), t.rfind(','));
    let plain = match (dot, comma) {
        (Some(d), Some(c)) if c > d => t.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => t.replace(',', ""),
        // uma vírgula só é decimal; várias separam os milhares
        (None, Some(_)) if t.matches(',').count() == 1 => t.replace(',', "."),
        (None, Some(_)) => t.replace(',', ""),
        (Some(_), None) if t.matches('.').count() > 1 => t.replace('.', ""),
        _ => t,
    };
    if number(&plain).is_some() { plain } else { s.trim().into() }
}

impl Table {
    fn column(&self, id: &str) -> Option<usize> {
        self.columns.iter().position(|c| c.id == id)
    }

    /// O número de uma casa. Vazia ou texto não conta como zero: não tem valor.
    pub fn cell(&self, row: usize, col: usize) -> Option<f64> {
        self.cell_at(row, col, 0)
    }

    fn cell_at(&self, row: usize, col: usize, deep: usize) -> Option<f64> {
        let c = self.columns.get(col)?;
        if self.fills(row, col) {
            let quote = self.quote(row)?;
            return if c.live == "price" { quote.price } else { quote.change };
        }
        if c.formula.trim().is_empty() {
            return number(self.rows.get(row)?.get(col)?);
        }
        // uma conta que usa a si mesma não termina
        if deep > 4 {
            return None;
        }
        let look = |name: &str| self.cell_at(row, self.column(name)?, deep + 1);
        Calc::new(&c.formula, &look, &|_, _, _| None).run()
    }

    /// O preço desta linha é buscado? Devolve onde ela está em `assets`.
    fn asset_at(&self, row: usize) -> Option<usize> {
        let name = self.rows.get(row)?.first()?;
        // enquanto se digita, duas linhas podem ter o mesmo nome por um momento
        let twins = self.rows[..row].iter().filter(|r| r.first() == Some(name)).count();
        self.assets.iter().enumerate().filter(|(_, a)| a.row == *name).nth(twins).map(|(i, _)| i)
    }

    pub fn quote(&self, row: usize) -> Option<&Quote> {
        self.quotes.get(&self.assets[self.asset_at(row)?].key())
    }

    /// Esta casa é preenchida pelo app, com o preço buscado?
    pub fn fills(&self, row: usize, col: usize) -> bool {
        self.columns.get(col).is_some_and(|c| !c.live.is_empty()) && self.asset_at(row).is_some()
    }

    pub fn drop_row(&mut self, row: usize) {
        if let Some(i) = self.asset_at(row) {
            self.assets.remove(i);
        }
        self.rows.remove(row);
    }

    pub fn text(&self, row: usize, col: usize) -> &str {
        self.rows.get(row).and_then(|r| r.get(col)).map_or("", String::as_str)
    }
}

impl Table {
    /// O endereço da busca sai daqui: só passam letras, números e um traço.
    fn check_assets(&self) -> Result<(), String> {
        let live: Vec<_> = self.columns.iter().skip(1).filter(|c| !c.live.is_empty()).collect();
        if self.columns[0].live.len() + live.iter().filter(|c| !LIVE.contains(&c.live.as_str()) || !c.formula.trim().is_empty()).count() > 0 {
            return Err(format!("in {}, live can't be used on the first column or together with a formula", self.id));
        }
        if live.is_empty() != self.assets.is_empty() || self.assets.len() > ASSETS {
            return Err(format!("{} needs both a live column and assets (at most {ASSETS}), or neither", self.id));
        }
        for (i, a) in self.assets.iter().enumerate() {
            if self.rows.iter().filter(|r| r.first() == Some(&a.row)).count() != 1 || self.assets[..i].iter().any(|o| o.row == a.row) {
                return Err(format!("the asset \"{}\" must have the name of exactly one row of {}", a.row, self.id));
            }
            let code = |s: &str, n: std::ops::RangeInclusive<usize>| n.contains(&s.len()) && s.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
            let paid = match a.from.as_str() {
                "currency" => a.symbol.split_once('-').filter(|(x, y)| code(x, 2..=8) && code(y, 3..=3)).map(|(_, y)| y),
                "stock" => code(&a.symbol, 4..=7).then_some("BRL"),
                "web" => (2..=80).contains(&a.symbol.chars().count()).then_some(""),
                _ => None,
            };
            let Some(paid) = paid else {
                return Err(format!("the symbol \"{}\" is not valid: currency is like USD-BRL, stock like PETR4, web is a short search", a.symbol));
            };
            // um preço em dólar numa coluna em reais erraria a conta sem ninguém ver
            let fits: &[&str] = match paid {
                "BRL" => &["R$"],
                "USD" => &["US$", "$"],
                "EUR" => &["€"],
                _ => continue,
            };
            if let Some(c) = live.iter().find(|c| c.live == "price" && !fits.contains(&c.unit.as_str())) {
                return Err(format!("{} is priced in {paid}, but the unit of {}.{} is \"{}\"", a.symbol, self.id, c.id, c.unit));
            }
        }
        Ok(())
    }
}

impl Recipe {
    /// O que este cartão busca: o ativo, o nome da linha e a unidade do preço.
    pub fn assets(&self) -> impl Iterator<Item = (&Asset, &str)> {
        self.tables.iter().flat_map(|t| {
            let unit = t.columns.iter().find(|c| c.live == "price").map_or("", |c| c.unit.as_str());
            t.assets.iter().map(move |a| (a, unit))
        })
    }

    pub fn table(&self, id: &str) -> Option<&Table> {
        self.tables.iter().find(|t| t.id == id)
    }

    fn place(&self, path: &str) -> Option<(&Table, usize)> {
        let (table, column) = path.split_once('.')?;
        let table = self.table(table)?;
        Some((table, table.column(column)?))
    }

    /// O valor de uma conta do cartão, se todos os números dela existem.
    pub fn value(&self, text: &str) -> Option<f64> {
        let call = |name: &str, path: &str, row: Option<&str>| {
            let (t, c) = self.place(path)?;
            if name == "at" {
                let row = t.rows.iter().position(|r| r.first().is_some_and(|n| n == row.unwrap_or_default()))?;
                return t.cell(row, c);
            }
            let all: Vec<f64> = (0..t.rows.len()).filter_map(|r| t.cell(r, c)).collect();
            Some(match name {
                "count" => t.rows.len() as f64,
                _ if all.is_empty() => return None,
                "sum" => all.iter().sum(),
                "avg" => all.iter().sum::<f64>() / all.len() as f64,
                "min" => all.iter().copied().fold(f64::MAX, f64::min),
                "max" => all.iter().copied().fold(f64::MIN, f64::max),
                "first" => all[0],
                "last" => all[all.len() - 1],
                _ => return None,
            })
        };
        Calc::new(text, &|_| None, &call).run()
    }

    /// Os números que faltam para as contas deste cartão.
    pub fn missing(&self) -> usize {
        self.tables.iter().map(|t| t.rows.iter().enumerate().map(|(n, r)| (1..t.columns.len()).filter(|c| !t.fills(n, *c) && t.columns[*c].formula.is_empty() && r.get(*c).is_none_or(|v| v.trim().is_empty())).count()).sum::<usize>()).sum()
    }

    /// Arruma o que não muda o sentido: linhas curtas, letras e tamanhos.
    pub fn tidy(&mut self) {
        self.title = self.title.trim().into();
        if !SIZES.contains(&self.size.as_str()) {
            self.size = "small".into();
        }
        if self.icon == NONE {
            self.icon.clear();
        }
        self.color = tone(&self.color).into();
        self.glow_strength = within(self.glow_strength, 1., 100.);
        for t in &mut self.tables {
            for c in t.columns.iter_mut().filter(|c| c.live == NONE) {
                c.live.clear();
            }
            for a in &mut t.assets {
                a.row = a.row.trim().into();
                a.symbol = if a.from == "web" { a.symbol.trim().into() } else { a.symbol.trim().to_uppercase() };
            }
            let wide = t.columns.len();
            for r in &mut t.rows {
                r.resize(wide, String::new());
                for (cell, c) in r.iter_mut().zip(&t.columns) {
                    *cell = if c.formula.trim().is_empty() { cell.trim().into() } else { String::new() };
                }
            }
        }
        for b in &mut self.blocks {
            b.tone = tone(&b.tone).into();
            b.fade = tone(&b.fade).into();
            b.stroke = within(b.stroke, 0.5, 8.);
            b.strength = within(b.strength, 1., 100.);
            b.tall = within(b.tall, 80., 400.);
            if !["on", "off"].contains(&b.shade.as_str()) {
                b.shade.clear();
            }
            if b.span == NONE || !SPANS.contains(&b.span.as_str()) {
                b.span.clear();
            }
        }
    }

    /// O que impede este cartão de ser desenhado, em palavras que o agente entende.
    pub fn check(&self) -> Result<(), String> {
        let fail = |s: String| Err(s);
        if self.title.is_empty() || self.title.chars().count() > 32 {
            return fail("title must have 1 to 32 characters".into());
        }
        if !self.icon.is_empty() && !ICONS.contains(&self.icon.as_str()) {
            return fail(format!("there is no icon \"{}\"", self.icon));
        }
        if self.tables.len() > 3 || self.blocks.is_empty() || self.blocks.len() > 5 {
            return fail("use at most 3 tables and 1 to 5 blocks".into());
        }
        for (i, t) in self.tables.iter().enumerate() {
            if !plain_id(&t.id) || self.tables[..i].iter().any(|o| o.id == t.id) {
                return fail(format!("table id \"{}\" must be unique, with lowercase letters, digits and _", t.id));
            }
            if t.columns.is_empty() || t.columns.len() > 6 || t.rows.len() > 200 {
                return fail(format!("table {} needs 1 to 6 columns and at most 200 rows", t.id));
            }
            if !t.columns[0].formula.trim().is_empty() {
                return fail(format!("the first column of {} names the row and has no formula", t.id));
            }
            for (n, c) in t.columns.iter().enumerate() {
                if !plain_id(&c.id) || t.columns[..n].iter().any(|o| o.id == c.id) {
                    return fail(format!("column id \"{}\" in {} must be unique, with lowercase letters, digits and _", c.id, t.id));
                }
                if c.unit.chars().count() > 8 {
                    return fail(format!("the unit of {}.{} is too long", t.id, c.id));
                }
                if !c.formula.trim().is_empty() {
                    // com todos os números iguais a 1, só um erro de escrita deixa a conta sem valor
                    let known = |name: &str| t.column(name).filter(|i| *i != n).map(|_| 1.);
                    if !Calc::new(&c.formula, &known, &|_, _, _| None).reads() {
                        return fail(format!("the formula \"{}\" can only use numbers, + - * / ( ) and other column ids of {}", c.formula, t.id));
                    }
                }
            }
            t.check_assets()?;
            if let Some(cell) = t.rows.iter().flat_map(|r| r.iter().skip(1)).find(|c| *c == HIDDEN) {
                return fail(format!("\"{cell}\" is only for a number the person typed before, in the same row and column"));
            }
        }
        for b in &self.blocks {
            let expr = |what: &str, text: &str| {
                let known = |name: &str, path: &str, row: Option<&str>| {
                    let (t, _) = self.place(path)?;
                    let fine = match name {
                        "at" => t.rows.iter().any(|r| r.first().map(String::as_str) == row),
                        _ => row.is_none() && ["sum", "avg", "min", "max", "first", "last", "count"].contains(&name),
                    };
                    fine.then_some(1.)
                };
                if Calc::new(text, &|_| None, &known).reads() {
                    Ok(())
                } else {
                    Err(format!("{what} \"{text}\" of the {} block is not a valid expression for these tables", b.kind))
                }
            };
            match b.kind.as_str() {
                "number" => expr("value", &b.value)?,
                "curve" if !b.value.trim().is_empty() => {
                    expr("value", &b.value)?;
                    let past = self.tables.iter().any(|t| b.value.contains(&format!("{}.", t.id)) && t.assets.iter().any(|a| a.from != "web"));
                    if !past {
                        return fail("curve with a value needs an expression over a table with assets from currency or stock. For dated numbers the person types, leave value empty and use table, x and y".into());
                    }
                }
                "change" | "ring" => {
                    expr("value", &b.value)?;
                    expr("goal", &b.goal)?;
                }
                "flow" => {
                    expr("value", &b.value)?;
                    expr("goal", &b.goal)?;
                    if b.y.len() != 3 || b.y.iter().any(|l| l.trim().is_empty() || l.chars().count() > 24) {
                        return fail("flow needs y with three short labels: what came in, what went out, what is left".into());
                    }
                }
                "history" => {
                    let known = self.table(&b.table).is_some_and(|t| t.assets.iter().any(|a| a.row == b.value && a.from != "web"));
                    if !known {
                        return fail("history needs table and, in value, the name of a row whose asset is from currency or stock".into());
                    }
                }
                "text" if b.value.trim().is_empty() || b.value.chars().count() > 160 => return fail("text needs 1 to 160 characters in value".into()),
                "usage" if b.agents.is_empty() || b.agents.iter().any(|a| !AGENTS.contains(&a.as_str())) => {
                    return fail("usage needs agents: claude, codex or gemini".into());
                }
                "curve" | "line" | "bars" | "columns" | "donut" | "list" => {
                    let Some(t) = self.table(&b.table) else { return fail(format!("the {} block has no table \"{}\"", b.kind, b.table)) };
                    let most = match b.kind.as_str() {
                        "curve" | "bars" | "donut" => 1,
                        "columns" => 2,
                        _ => 3,
                    };
                    if t.column(&b.x) != Some(0) || b.y.is_empty() || b.y.len() > most || b.y.iter().any(|y| t.column(y).is_none_or(|i| i == 0)) {
                        return fail(format!("the {} block needs x as the first column of {} and y with 1 to {most} of its other column ids", b.kind, t.id));
                    }
                }
                "text" | "usage" | "now" => {}
                k => return fail(format!("there is no block \"{k}\"")),
            }
            if b.label.chars().count() > 48 || b.unit.chars().count() > 8 {
                return fail(format!("the label or the unit of the {} block is too long", b.kind));
            }
        }
        Ok(())
    }

    pub fn set(&mut self, t: usize, r: usize, c: usize, text: String) {
        if let Some(cell) = self.tables.get_mut(t).and_then(|t| t.rows.get_mut(r)).and_then(|r| r.get_mut(c)) {
            *cell = text;
        }
    }

    /// Muda o nome de uma linha, e as contas que a procuram pelo nome vão junto.
    pub fn rename_row(&mut self, t: usize, r: usize, name: &str) {
        let name = name.replace(['"', '\''], "");
        let Some(old) = self.tables.get(t).map(|t| t.text(r, 0).to_string()) else { return };
        let id = self.tables[t].id.clone();
        if let Some(i) = self.tables[t].asset_at(r) {
            self.tables[t].assets[i].row = name.clone();
        }
        if self.needs_row(t, r) {
            for b in &mut self.blocks {
                if b.kind == "history" {
                    if b.table == id && b.value == old {
                        b.value = name.clone();
                    }
                    continue;
                }
                for e in [&mut b.value, &mut b.goal] {
                    *e = e.replace(&format!("\"{old}\""), &format!("\"{name}\"")).replace(&format!("'{old}'"), &format!("'{name}'"));
                }
            }
        }
        self.set(t, r, 0, name);
    }

    /// Alguma conta procura esta linha pelo nome?
    pub fn needs_row(&self, t: usize, r: usize) -> bool {
        let Some(table) = self.tables.get(t) else { return false };
        let name = table.text(r, 0);
        // outra linha com o mesmo nome atende a conta
        let twin = table.rows.iter().enumerate().any(|(i, x)| i < r && x.first().is_some_and(|n| n == name));
        let drawn = self.blocks.iter().any(|b| b.kind == "history" && b.table == table.id && b.value == name);
        !twin && (drawn || self.blocks.iter().filter(|b| b.kind != "text").flat_map(|b| [&b.value, &b.goal]).any(|e| {
            e.contains(&format!("{}.", table.id)) && (e.contains(&format!("\"{name}\"")) || e.contains(&format!("'{name}'")))
        }))
    }

    /// Para o agente: os números viram "*", os nomes das linhas ficam.
    pub fn hidden(&self) -> Self {
        let mut r = self.clone();
        r.tables.iter_mut().for_each(|t| t.quotes.clear());
        for cell in r.tables.iter_mut().flat_map(|t| &mut t.rows).flat_map(|r| r.iter_mut().skip(1)) {
            if number(cell).is_some() {
                *cell = HIDDEN.into();
            }
        }
        r
    }

    /// Devolve os números escondidos aos lugares deles, pela tabela, pela linha e pela coluna.
    pub fn reveal(&mut self, old: &Recipe) {
        // os preços já buscados continuam, mesmo que a tabela tenha mudado de nome
        let known: BTreeMap<_, _> = old.tables.iter().flat_map(|t| t.quotes.clone()).collect();
        for t in &mut self.tables {
            t.quotes = t.assets.iter().filter_map(|a| Some((a.key(), known.get(&a.key())?.clone()))).collect();
            let Some(before) = old.table(&t.id) else { continue };
            for row in &mut t.rows {
                let Some(name) = row.first().cloned() else { continue };
                let Some(was) = before.rows.iter().position(|r| r.first() == Some(&name)) else { continue };
                for (i, c) in t.columns.iter().enumerate().skip(1) {
                    if let Some(cell) = row.get_mut(i).filter(|v| *v == HIDDEN)
                        && let Some(col) = before.column(&c.id)
                    {
                        *cell = before.text(was, col).into();
                    }
                }
            }
        }
    }
}

/// Uma medida pedida, dentro do que se consegue ler; zero ou menos é "a de sempre".
fn within(v: f64, least: f64, most: f64) -> f64 {
    if v > 0. { v.clamp(least, most) } else { 0. }
}

/// As cores de antes da 0.73 tinham outros nomes.
fn tone(s: &str) -> &'static str {
    match s {
        "accent" => "blue",
        "good" => "green",
        "warning" => "yellow",
        _ => TONES.into_iter().find(|t| *t == s).unwrap_or("plain"),
    }
}

fn plain_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

type Look<'a> = &'a dyn Fn(&str) -> Option<f64>;
type Call<'a> = &'a dyn Fn(&str, &str, Option<&str>) -> Option<f64>;

/// Uma conta: números, + - * /, parênteses, nomes e `função(tabela.coluna, "linha")`.
struct Calc<'a> {
    rest: &'a str,
    look: Look<'a>,
    call: Call<'a>,
    /// a escrita está errada (diferente de faltar um número)
    bad: bool,
    deep: usize,
}

impl<'a> Calc<'a> {
    fn new(text: &'a str, look: Look<'a>, call: Call<'a>) -> Self {
        Self { rest: text, look, call, bad: text.len() > 300, deep: 0 }
    }

    fn run(mut self) -> Option<f64> {
        let v = self.sum();
        if !self.rest.trim().is_empty() || self.bad { None } else { v.filter(|v| v.is_finite()) }
    }

    /// Está bem escrita, e todo nome existe? Dividir por zero aqui não importa: os números são de mentira.
    fn reads(mut self) -> bool {
        let v = self.sum();
        self.rest.trim().is_empty() && !self.bad && v.is_some()
    }

    fn eat(&mut self, c: char) -> bool {
        self.rest = self.rest.trim_start();
        let hit = self.rest.strip_prefix(c);
        self.rest = hit.unwrap_or(self.rest);
        hit.is_some()
    }

    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product();
        loop {
            let sign = if self.eat('+') { 1. } else if self.eat('-') { -1. } else { return v };
            let next = self.product();
            v = v.zip(next).map(|(a, b)| a + sign * b);
        }
    }

    fn product(&mut self) -> Option<f64> {
        let mut v = self.atom();
        loop {
            if self.eat('*') {
                let next = self.atom();
                v = v.zip(next).map(|(a, b)| a * b);
            } else if self.eat('/') {
                let next = self.atom();
                v = v.zip(next).map(|(a, b)| a / b);
            } else {
                return v;
            }
        }
    }

    fn word(&mut self, ok: impl Fn(char) -> bool) -> &'a str {
        self.rest = self.rest.trim_start();
        let end = self.rest.find(|c| !ok(c)).unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        word
    }

    fn atom(&mut self) -> Option<f64> {
        self.deep += 1;
        if self.deep > 60 {
            self.bad = true;
            self.rest = "";
            return None;
        }
        if self.eat('-') {
            return self.atom().map(|v| -v);
        }
        if self.eat('(') {
            let v = self.sum();
            self.bad |= !self.eat(')');
            return v;
        }
        let n = self.word(|c| c.is_ascii_digit() || c == '.');
        if !n.is_empty() {
            let v = number(n);
            self.bad |= v.is_none();
            return v;
        }
        let name = self.word(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if name.is_empty() {
            self.bad = true;
            return None;
        }
        if !self.eat('(') {
            return (self.look)(name);
        }
        let path = self.word(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.');
        let mut row = None;
        if self.eat(',') {
            let quote = if self.eat('"') { '"' } else if self.eat('\'') { '\'' } else { '\0' };
            match self.rest.split_once(quote) {
                Some((text, rest)) if quote != '\0' => (row, self.rest) = (Some(text), rest),
                _ => self.bad = true,
            }
        }
        self.bad |= !self.eat(')');
        (self.call)(name, path, row)
    }
}

/// Um número com a unidade, escrito por extenso: "R$ 21.852,30", "US$ 1,200", "62%".
pub fn show(v: f64, unit: &str) -> String {
    let money = ["R$", "US$", "$", "€", "£"].contains(&unit);
    let whole = (v - v.round()).abs() < 1e-9;
    let places = match v.abs() {
        a if a >= 100_000. || (whole && !money) => 0,
        _ if money && whole => 0,
        _ if money => 2,
        a if a >= 100. => 1,
        a if a >= 0.1 => 2,
        _ => 4,
    };
    let text = format!("{:.places$}", v.abs());
    let (int, dec) = text.split_once('.').unwrap_or((&text, ""));
    let dec = if money { dec } else { dec.trim_end_matches('0') };
    let (thousand, point) = if unit == "R$" { ('.', ',') } else { (',', '.') };
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            out.push(thousand);
        }
        out.push(c);
    }
    if !dec.is_empty() {
        out.push(point);
        out.push_str(dec);
    }
    let sign = if v < 0. && out.chars().any(|c| c.is_ascii_digit() && c != '0') { "−" } else { "" };
    match unit {
        "" => format!("{sign}{out}"),
        "%" => format!("{sign}{out}%"),
        "$" | "€" | "£" => format!("{sign}{unit}{out}"),
        "R$" | "US$" => format!("{sign}{unit} {out}"),
        _ => format!("{sign}{out} {unit}"),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// O que o Sonnet devolveu de verdade para "meus ativos".
    pub fn assets() -> Recipe {
        serde_json::from_value(json!({"title": "Meus ativos", "size": "medium", "tables": [{"id": "ativos", "label": "Ativos",
            "columns": [{"id": "ativo", "label": "Ativo", "unit": "", "formula": ""}, {"id": "quantidade", "label": "Quantidade", "unit": "", "formula": ""},
                {"id": "preco", "label": "Preço", "unit": "R$", "formula": ""}, {"id": "valor", "label": "Valor", "unit": "R$", "formula": "quantidade * preco"}],
            "rows": [["PETR4", "100", "41.57", ""], ["VALE3", "40", "55.09", ""], ["Dólar", "1200", "", ""]]}],
            "blocks": [{"kind": "number", "label": "Total", "value": "sum(ativos.valor)", "unit": "R$", "tone": "plain"},
                {"kind": "list", "table": "ativos", "x": "ativo", "y": ["quantidade", "preco", "valor"], "tone": "plain"}]}))
        .unwrap()
    }

    #[test]
    fn the_app_does_the_math() {
        let mut r = assets();
        r.tidy();
        r.check().unwrap();
        assert_eq!(r.value("sum(ativos.valor)"), Some(4157. + 40. * 55.09));
        assert_eq!((r.tables[0].cell(2, 3), r.missing()), (None, 1));
        assert_eq!(r.value("at(ativos.preco, \"VALE3\") * 2 - 0.18"), Some(110.));
        assert_eq!(r.value("-(1 + 2) * 3 / 2"), Some(-4.5));
        for bad in ["1 +", "sum(nada.x)", "exec(ativos.valor)", "1 / 0", "", "sum(ativos.valor", "2 3", "at(ativos.preco, VALE3)"] {
            assert_eq!(r.value(bad), None, "{bad}");
        }
        assert_eq!(r.value(&"(".repeat(200)), None);
        // uma conta que volta para si mesma não trava
        r.tables[0].columns[2].formula = "valor".into();
        assert_eq!(r.value("sum(ativos.valor)"), None);
    }

    #[test]
    fn a_wrong_recipe_never_reaches_the_page() {
        let wrong = |change: &dyn Fn(&mut Recipe)| {
            let mut r = assets();
            change(&mut r);
            r.tidy();
            r.check().unwrap_err()
        };
        assert!(wrong(&|r| r.blocks[0].value = "sum(ativos.total)".into()).contains("sum(ativos.total)"));
        assert!(wrong(&|r| r.blocks[1].y = vec!["ativo".into()]).contains("list"));
        assert!(wrong(&|r| r.blocks[1].kind = "html".into()).contains("html"));
        assert!(wrong(&|r| r.tables[0].columns[3].formula = "valor * 2".into()).contains("formula"));
        assert!(wrong(&|r| r.tables[0].rows[2][2] = "*".into()).contains("typed before"));
        assert!(wrong(&|r| r.blocks.clear()).contains("blocks"));
        assert!(wrong(&|r| r.title = "x".repeat(40)).contains("title"));
    }

    #[test]
    fn the_agent_never_sees_the_numbers() {
        let old = assets();
        let sent = serde_json::to_string(&old.hidden()).unwrap();
        assert!(sent.contains("PETR4") && !sent.contains("41.57") && !sent.contains("1200"));
        // ele troca a ordem, tira uma linha, põe outra e muda um número
        let mut new = old.hidden();
        new.tables[0].rows = vec![
            vec!["VALE3".into(), "*".into(), "*".into(), String::new()],
            vec!["PETR4".into(), "120".into(), "*".into(), String::new()],
            vec!["BBAS3".into(), String::new(), String::new(), String::new()],
        ];
        new.reveal(&old);
        assert_eq!(new.tables[0].rows[0], ["VALE3", "40", "55.09", ""]);
        assert_eq!(new.tables[0].rows[1], ["PETR4", "120", "41.57", ""]);
        new.check().unwrap();
    }

    #[test]
    fn numbers_are_read_and_written_like_people_do() {
        for (from, to) in [("1.234,5", "1234.5"), ("1,234.5", "1234.5"), ("R$ 12,50", "12.50"), ("1.234.567", "1234567"), ("41.57", "41.57"), ("62%", "62"), ("Itália", "Itália"), ("", "")] {
            assert_eq!(typed(from), to);
        }
        for (v, unit, text) in [
            (21852.3, "R$", "R$ 21.852,30"),
            (6200., "R$", "R$ 6.200"),
            (1234567.8, "US$", "US$ 1,234,568"),
            (-3.5, "$", "−$3.50"),
            (62., "%", "62%"),
            (0.0213, "", "0.0213"),
            (1200., "kg", "1,200 kg"),
            (-0.0001, "%", "−0.0001%"),
        ] {
            assert_eq!(show(v, unit), text);
        }
    }

    #[test]
    fn a_row_can_change_its_name() {
        let mut r = assets();
        r.blocks[0].value = "at(ativos.preco, \"PETR4\")".into();
        assert!(r.needs_row(0, 0) && !r.needs_row(0, 1));
        // letra por letra, passando pelo nome vazio
        for name in ["PETR", "", "Petrobras"] {
            r.rename_row(0, 0, name);
        }
        assert_eq!((r.value(&r.blocks[0].value), r.tables[0].text(0, 0)), (Some(41.57), "Petrobras"));
        r.check().unwrap();
    }

    #[test]
    fn every_field_is_required_in_the_schema() {
        fn walk(v: &Value) {
            if let Some(p) = v["properties"].as_object() {
                assert_eq!(p.len(), v["required"].as_array().unwrap().len());
                assert_eq!(v["additionalProperties"], false);
                p.values().for_each(walk);
            }
            if v["items"].is_object() {
                walk(&v["items"]);
            }
        }
        walk(&schema());
    }

    /// Dólar e PETR4 buscados, e uma linha digitada.
    pub fn priced() -> Recipe {
        let mut r = assets();
        let t = &mut r.tables[0];
        t.columns[2].live = "price".into();
        t.assets = vec![
            Asset { row: "PETR4".into(), from: "stock".into(), symbol: "petr4".into() },
            Asset { row: "Dólar".into(), from: "currency".into(), symbol: "usd-brl".into() },
        ];
        r.tidy();
        r
    }

    #[test]
    fn a_price_fills_the_card() {
        let mut r = priced();
        r.check().unwrap();
        // o preço digitado antes não vale na linha que se busca
        assert_eq!((r.tables[0].cell(0, 2), r.missing()), (None, 0));
        r.tables[0].quotes.insert("stock:PETR4".into(), Quote { price: Some(40.), ..Default::default() });
        r.tables[0].quotes.insert("currency:USD-BRL".into(), Quote { price: Some(5.), ..Default::default() });
        assert_eq!(r.value("sum(ativos.valor)"), Some(4000. + 40. * 55.09 + 6000.));
        // o agente não vê os preços, e eles voltam
        let mut new = r.hidden();
        assert!(!serde_json::to_string(&new).unwrap().contains("quotes"));
        new.tables[0].id = "carteira".into();
        new.reveal(&r);
        assert_eq!(new.tables[0].quotes.len(), 2);
        // o nome novo continua com o preço, também passando pelo nome de outra linha
        for name in ["PETR", "VALE3", "Petrobras"] {
            r.rename_row(0, 0, name);
        }
        assert_eq!((r.tables[0].cell(0, 2), r.tables[0].cell(1, 2)), (Some(40.), Some(55.09)));
        r.tables[0].drop_row(0);
        assert_eq!(r.tables[0].assets.len(), 1);
        r.check().unwrap();
    }

    #[test]
    fn a_wrong_asset_is_refused() {
        let wrong = |change: &dyn Fn(&mut Table)| {
            let mut r = priced();
            change(&mut r.tables[0]);
            r.tidy();
            r.check().unwrap_err()
        };
        assert!(wrong(&|t| t.assets[0].symbol = "../x?y=1".into()).contains("not valid"));
        assert!(wrong(&|t| t.assets[1].symbol = "BTC-USD".into()).contains("priced in USD"));
        assert!(wrong(&|t| t.assets[0].row = "ITUB4".into()).contains("exactly one row"));
        assert!(wrong(&|t| t.assets.clear()).contains("neither"));
        assert!(wrong(&|t| t.columns[3].live = "change".into()).contains("formula"));
    }

    #[test]
    fn measures_stay_readable() {
        assert_eq!([0., -3., 0.1, 1.5, 90., f64::NAN].map(|v| within(v, 0.5, 8.)), [0., 0., 0.5, 1.5, 8., 0.]);
        // um cartão de antes não tem as medidas
        assert_eq!(assets().blocks[0].stroke, 0.);
    }

    #[test]
    fn old_cards_keep_their_colors() {
        assert_eq!(["accent", "good", "warning", "plain", "red", "gold"].map(tone), ["blue", "green", "yellow", "plain", "red", "plain"]);
    }
}
