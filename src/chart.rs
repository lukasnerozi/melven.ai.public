//! Gráfico que o Claude pede pela ferramenta `chart`: lê a tabela enviada e desenha no chat.
use crate::ds::{self, ds};
use gpui_kit::component::StyledExt;
use gpui_kit::component::chart::{AreaChart, BarChart};
use gpui_kit::component::plot::shape::BarAlignment;
use gpui_kit::prelude::*;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

/// O que fica guardado na conversa. Sem pontos, aparece só o resumo da ferramenta.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Chart {
    pub id: String,
    title: String,
    unit: String,
    /// "line", "columns" ou "bars"
    form: String,
    series: Vec<String>,
    /// rótulo e um valor por série
    points: Vec<(String, Vec<f64>)>,
    /// linhas sem todos os valores, que ficaram fora do desenho
    skipped: usize,
    /// resposta da ferramenta; só existe quando ela aceitou o pedido
    pub note: Option<String>,
}

const MAX_BARS: usize = 24;
const MAX_SERIES: usize = 8;

pub fn is_tool(name: &str) -> bool {
    name.contains("easel") && name.ends_with("chart")
}

/// Tabela em JSON, CSV, TSV ou com barras (markdown, SQL): cabeçalho e linhas.
fn table(data: &Value) -> Option<(Vec<String>, Vec<Vec<String>>)> {
    let cell = |v: &Value| match v {
        Value::Null => String::new(),
        Value::String(s) => s.trim().to_string(),
        v => v.to_string(),
    };
    let parsed;
    let records = match data {
        Value::Array(list) => Some(list),
        Value::String(s) => {
            parsed = serde_json::from_str::<Value>(s).ok();
            parsed.as_ref().and_then(Value::as_array)
        }
        _ => None,
    };
    if let Some(list) = records {
        let mut head: Vec<String> = vec![];
        for key in list.iter().filter_map(Value::as_object).flat_map(|o| o.keys()) {
            if !head.contains(key) {
                head.push(key.clone());
            }
        }
        let rows = list.iter().map(|o| head.iter().map(|k| cell(&o[k.as_str()])).collect()).collect();
        return (!head.is_empty()).then_some((head, rows));
    }
    let text = data.as_str()?;
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next()?;
    let mark = ['|', '\t', ',', ';'].into_iter().find(|m| first.contains(*m))?;
    let cut = |line: &str| -> Vec<String> {
        let line = if mark == '|' { line.trim_matches('|') } else { line };
        let (mut out, mut quoted) = (vec![String::new()], false);
        for c in line.chars() {
            match c {
                '"' => quoted = !quoted,
                c if c == mark && !quoted => out.push(String::new()),
                c => out.last_mut().unwrap().push(c),
            }
        }
        out.into_iter().map(|c| c.trim().to_string()).collect()
    };
    let rule = |l: &&str| !l.chars().all(|c| "|-+: ".contains(c));
    Some((cut(first), lines.filter(rule).map(cut).collect()))
}

/// "5.56", "R$ 1,234.5", "12%", "30 ms".
fn number(s: &str) -> Option<f64> {
    let s = s.trim().trim_start_matches(['R', '$', '€', '£', ' ']).replace(',', "");
    let end = s.find(|c: char| !(c.is_ascii_digit() || "+-.eE".contains(c))).unwrap_or(s.len());
    s[..end].parse().ok().filter(|v: &f64| v.is_finite())
}

/// Data ISO: (ano, mês, dia, "HH:MM").
fn date(s: &str) -> Option<(&str, usize, u32, &str)> {
    let (day, hour) = s.split_once(['T', ' ']).unwrap_or((s, ""));
    let mut it = day.split('-');
    let (y, m, d) = (it.next()?, it.next()?.parse().ok()?, it.next().unwrap_or("0").parse().ok()?);
    (y.len() == 4 && y.parse::<u32>().is_ok() && (1..=12).contains(&m) && d <= 31 && it.next().is_none())
        .then_some((y, m, d, hour.get(..5).unwrap_or("")))
}

/// "2026-10-01" vira "Oct 1"; outros textos ficam como estão.
pub fn label(s: &str) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    match date(s) {
        Some((y, m, 0, _)) => format!("{} {y}", MONTHS[m - 1]),
        Some((_, m, d, "")) => format!("{} {d}", MONTHS[m - 1]),
        Some((_, m, d, hour)) => format!("{} {d}, {hour}", MONTHS[m - 1]),
        None => s.into(),
    }
}

impl Chart {
    pub fn new(id: &str, input: &Value) -> Self {
        let text = |k: &str| input[k].as_str().unwrap_or("").to_string();
        let mut chart = Self { id: id.into(), title: text("title"), unit: text("unit"), ..Default::default() };
        chart.read(input);
        chart
    }

    fn read(&mut self, input: &Value) -> Option<()> {
        let (head, rows) = table(&input["data"])?;
        let at = |name: &str| head.iter().position(|h| h == name);
        let names = |k: &str| -> Vec<usize> {
            input[k].as_array().into_iter().flatten().filter_map(|v| at(v.as_str()?)).collect()
        };
        let cell = |row: &[String], i: usize| row.get(i).cloned().unwrap_or_default();
        let by = names("by");
        let x = match input["x"].as_str() {
            Some(name) => at(name)?,
            None => (0..head.len()).find(|i| !by.contains(i))?,
        };
        let mut ys = names("y");
        if ys.is_empty() {
            ys = (0..head.len())
                .filter(|i| *i != x && !by.contains(i) && rows.iter().any(|r| number(&cell(r, *i)).is_some()))
                .collect();
        }
        // junta as linhas de mesmo x e mesma série
        let mut series: Vec<String> = vec![];
        let mut order: Vec<String> = vec![];
        let mut values: HashMap<(usize, usize), Vec<f64>> = HashMap::new();
        let mut spots: HashMap<String, usize> = HashMap::new();
        for row in &rows {
            let key = cell(row, x);
            let spot = *spots.entry(key.clone()).or_insert_with(|| {
                order.push(key);
                order.len() - 1
            });
            let group = by.iter().map(|&i| cell(row, i)).collect::<Vec<_>>().join(" · ");
            for &y in &ys {
                let name = match (group.is_empty(), ys.len()) {
                    (true, _) => head[y].clone(),
                    (_, 1) => group.clone(),
                    _ => format!("{group} · {}", head[y]),
                };
                let s = series.iter().position(|n| *n == name).unwrap_or_else(|| {
                    series.push(name);
                    series.len() - 1
                });
                if let Some(v) = number(&cell(row, y)) {
                    values.entry((spot, s)).or_default().push(v);
                }
            }
        }
        if series.is_empty() || series.len() > MAX_SERIES {
            return None;
        }
        let join = |v: &Vec<f64>| match input["combine"].as_str() {
            Some("sum") => v.iter().sum(),
            Some("mean") => v.iter().sum::<f64>() / v.len() as f64,
            Some("max") => v.iter().copied().fold(f64::MIN, f64::max),
            Some("min") => v.iter().copied().fold(f64::MAX, f64::min),
            _ => v[v.len() - 1],
        };
        let get = |spot, s| values.get(&(spot, s)).map(join);
        let times = order.iter().all(|k| date(k).is_some());
        let mut form = match input["form"].as_str() {
            Some("bars" | "share") => "bars",
            Some("columns") if times && series.len() == 1 => "columns",
            Some(_) if times => "line",
            None if times => "line",
            _ => "bars",
        };
        if form != "bars" && order.len() < 2 {
            form = "bars";
        }
        if form == "bars" {
            // barras têm uma série só: as outras entram no nome
            for (spot, key) in order.iter().enumerate() {
                for (s, name) in series.iter().enumerate() {
                    let name = if series.len() == 1 { label(key) } else { format!("{} · {name}", label(key)) };
                    match get(spot, s) {
                        Some(v) => self.points.push((name, vec![v])),
                        None => self.skipped += 1,
                    }
                }
            }
            self.points.sort_by(|a, b| b.1[0].total_cmp(&a.1[0]));
            let top = input["top"].as_u64().map_or(MAX_BARS, |n| (n as usize).clamp(1, 40));
            self.skipped += self.points.len().saturating_sub(top);
            self.points.truncate(top);
            series.truncate(1);
        } else {
            for (spot, key) in order.iter().enumerate() {
                let row: Vec<f64> = (0..series.len()).filter_map(|s| get(spot, s)).collect();
                if row.len() == series.len() {
                    self.points.push((key.clone(), row));
                } else {
                    self.skipped += 1;
                }
            }
            // datas ISO ordenam como texto
            self.points.sort_by(|a, b| a.0.cmp(&b.0));
            if self.points.len() < 2 {
                self.points.clear();
            }
        }
        self.form = form.into();
        self.series = series;
        Some(())
    }

    fn range(&self) -> (f64, f64) {
        self.points
            .iter()
            .flat_map(|p| p.1.iter().copied())
            .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
    }
}

/// Valor com a unidade: "R$ 5,66", "12.5%", "30 ms".
fn show(v: f64, unit: &str, places: usize) -> String {
    let short = |v: f64, end| format!("{v:.1}{end}").replace(".0", "");
    let n = match v.abs() {
        a if a >= 1e9 => short(v / 1e9, "B"),
        a if a >= 1e6 => short(v / 1e6, "M"),
        a if a >= 1e4 => short(v / 1e3, "k"),
        _ => format!("{v:.places$}"),
    };
    match unit {
        "" => n,
        "R$" => format!("R$ {}", n.replace('.', ",")),
        "$" | "€" | "£" => format!("{unit}{n}"),
        "%" => format!("{n}%"),
        _ => format!("{n} {unit}"),
    }
}

/// Casas decimais para distinguir valores nesta faixa.
pub fn places(span: f64) -> usize {
    match span {
        s if s >= 20. => 0,
        s if s >= 5. => 1,
        s if s >= 0.05 => 2,
        _ => 4,
    }
}

pub fn color(i: usize) -> Hsla {
    rgb([0xf0964a, 0x5b8def, 0x4fb8a0, 0xc084fc, 0xe0709a, 0xd4b84a, 0x7fb2d9, 0x9a9a9a][i % 8]).into()
}

/// Já lido, para não reler o texto a cada quadro.
fn ready(text: &str) -> Option<Arc<Chart>> {
    static READY: LazyLock<Mutex<HashMap<String, Arc<Chart>>>> = LazyLock::new(Default::default);
    let mut ready = READY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(chart) = ready.get(text) {
        return Some(chart.clone());
    }
    let chart: Chart = serde_json::from_str(text).ok()?;
    // sem resposta da ferramenta ainda (ou ela recusou o pedido): nada a mostrar
    chart.note.as_ref()?;
    let chart = Arc::new(chart);
    ready.insert(text.into(), chart.clone());
    Some(chart)
}

pub fn render(id: usize, text: &str, cx: &App) -> Option<AnyElement> {
    let chart = ready(text)?;
    let d = ds(cx);
    let (lo, hi) = chart.range();
    let unit = chart.unit.clone();
    let exact = places((hi - lo).min(hi.abs())).max(if hi.fract() != 0. || lo.fract() != 0. { 2 } else { 0 });
    let value = {
        let unit = unit.clone();
        move |v: f64| SharedString::from(show(v, &unit, exact))
    };
    let plot = if chart.points.is_empty() {
        let note = chart.note.clone().unwrap_or_default();
        return Some(card(&d).child(div().text_size(px(12.)).line_height(px(18.)).text_color(d.text_secondary).child(note)).into_any_element());
    } else if chart.form == "line" {
        // o eixo não parte do zero: a variação é o que interessa numa linha
        let pad = if hi > lo { (hi - lo) * 0.08 } else { hi.abs().max(1.) * 0.1 };
        let axis = places(hi - lo);
        let mut el = AreaChart::new(chart.points.clone())
            .id(("chart", id))
            .appear(false)
            .x(|p: &(String, Vec<f64>)| SharedString::from(label(&p.0)))
            .y_domain(lo - pad, hi + pad)
            .y_axis(true)
            .y_tick_format(move |v| show(v, &unit, axis))
            .x_tick_count(chart.points.len().min(6))
            .tooltip_value(move |_, _, v| value(v));
        for (i, name) in chart.series.iter().enumerate() {
            let fill = if chart.series.len() == 1 { 0.12 } else { 0. };
            el = el
                .y(move |p: &(String, Vec<f64>)| p.1[i])
                .stroke(color(i))
                .fill(color(i).opacity(fill))
                .linear()
                .name(name.clone());
        }
        div().h(px(220.)).child(el)
    } else {
        let bars = chart.form == "bars";
        let axis = places(hi - lo.min(0.));
        let el = BarChart::new(chart.points.clone())
            .id(("chart", id))
            .appear(false)
            .band(|p: &(String, Vec<f64>)| SharedString::from(label(&p.0)))
            .value(|p: &(String, Vec<f64>)| p.1[0])
            .fill(|_, _, _, _| color(0))
            .name(chart.series.first().cloned().unwrap_or_default())
            .corner_radii(px(3.))
            .tooltip_value({
                let value = value.clone();
                move |_, v| value(v)
            });
        if bars {
            let el = el.alignment(BarAlignment::Left).label(move |p: &(String, Vec<f64>)| value(p.1[0]));
            div().h(px(28. * chart.points.len() as f32 + 12.)).child(el)
        } else {
            let el = el
                .value_axis(true)
                .value_tick_format(move |v| show(v, &unit, axis))
                .band_tick_count(chart.points.len().min(6));
            div().h(px(220.)).child(el)
        }
    };
    let mut legend = div().h_flex().flex_wrap().gap(px(12.));
    if chart.series.len() > 1 {
        for (i, name) in chart.series.iter().enumerate() {
            legend = legend.child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().size(px(8.)).rounded_full().bg(color(i)))
                    .child(name.clone()),
            );
        }
    }
    if chart.skipped > 0 {
        legend = legend.child(format!("{} not shown", chart.skipped));
    }
    let small = chart.series.len() > 1 || chart.skipped > 0;
    Some(
        card(&d)
            .when(!chart.title.is_empty(), |s| {
                s.child(
                    div()
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(d.text_primary)
                        .child(chart.title.clone()),
                )
            })
            .child(plot)
            .when(small, |s| s.child(legend.text_size(px(12.)).line_height(px(16.)).text_color(d.text_secondary)))
            .into_any_element(),
    )
}

fn card(d: &ds::Ds) -> Div {
    div()
        .v_flex()
        .w_full()
        .min_w_0()
        .gap(px(12.))
        .p(px(16.))
        .my(px(4.))
        .rounded(px(14.))
        .bg(d.surface)
        .shadow(d.shadow_surface())
}

#[cfg(test)]
mod tests {
    use super::{Chart, label, number, show};
    use serde_json::json;

    #[test]
    fn reads_every_kind_of_table() {
        let csv = Chart::new("1", &json!({"data":"dia,usd\n2026-10-02,5.2\n2026-10-01,5.1\n2026-10-03,\n","x":"dia","y":["usd"]}));
        assert_eq!((csv.form.as_str(), csv.skipped), ("line", 1));
        assert_eq!(csv.points, [("2026-10-01".to_string(), vec![5.1]), ("2026-10-02".to_string(), vec![5.2])]);
        let md = Chart::new("2", &json!({"data":"| nome | n |\n|---|--:|\n| a | 1 |\n| b | 1,200 |"}));
        assert_eq!(md.form, "bars");
        assert_eq!(md.points, [("b".to_string(), vec![1200.]), ("a".to_string(), vec![1.])]);
        let split = Chart::new("3", &json!({"data":[
            {"t":"2026-01","k":"x","v":1},{"t":"2026-01","k":"x","v":2},{"t":"2026-01","k":"y","v":5},
            {"t":"2026-02","k":"x","v":4},{"t":"2026-02","k":"y","v":6}],"x":"t","y":["v"],"by":["k"],"combine":"sum"}));
        assert_eq!(split.series, ["x", "y"]);
        assert_eq!(split.points[0], ("2026-01".to_string(), vec![3., 5.]));
        // sem dados (a ferramenta usou o resultado anterior) sobra o resumo
        assert!(Chart::new("4", &json!({"title":"t"})).points.is_empty());
        assert!(Chart::new("5", &json!({"data":"a,b\n1","x":"nada"})).points.is_empty());
    }

    #[test]
    fn labels_and_numbers() {
        assert_eq!(label("2026-10-01"), "Oct 1");
        assert_eq!(label("2026-10-01T14:30:00Z"), "Oct 1, 14:30");
        assert_eq!(label("2026-10"), "Oct 2026");
        assert_eq!(label("maçã"), "maçã");
        assert_eq!(number("R$ 5.56"), Some(5.56));
        assert_eq!(number("12%"), Some(12.));
        assert_eq!(number("n/a"), None);
        assert_eq!(show(5.656, "R$", 2), "R$ 5,66");
        assert_eq!(show(1_500_000., "", 0), "1.5M");
    }
}
