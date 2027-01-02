//! Parametric part modelling in the spirit of SolidCraft: named parameters
//! drive a feature timeline (extrude, cut, hole, revolve, linear and circular
//! patterns, mirror) that is evaluated with solid CSG. Parts show mass
//! properties, export to STL / OBJ / glTF, and can be placed in the building as
//! equipment so they appear in the plan, the 3D view, the schedules and the BOM.

use crate::app::{App, Pane, Tab};
use crate::i18n::t;
use crate::model::*;
use crate::theme::{self, mix};
use crate::view3d::{v3, Cam3d, Face, V3};
use eframe::egui::{self, pos2, vec2, Align2, Color32, PointerButton, Pos2, Rect, RichText, Sense, Shape, Stroke};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

type Vars = HashMap<String, f64>;

// ===========================================================================
// Part definition
// ===========================================================================

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Param {
    pub name: String,
    pub expr: String,
    #[serde(default)]
    pub note: String,
}

fn prm(name: &str, expr: &str, note: &str) -> Param {
    Param { name: name.into(), expr: expr.into(), note: note.into() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SketchPlane {
    Top,
    Front,
    Right,
}

impl SketchPlane {
    pub const ALL: [SketchPlane; 3] = [SketchPlane::Top, SketchPlane::Front, SketchPlane::Right];
    pub fn name(self) -> &'static str {
        match self {
            SketchPlane::Top => t("평면 XY (위)", "Top plane XY"),
            SketchPlane::Front => t("정면 XZ (앞)", "Front plane XZ"),
            SketchPlane::Right => t("우측면 YZ (옆)", "Right plane YZ"),
        }
    }
    /// Sketch axes (u, v), normal and origin; the offset is the coordinate along the normal.
    fn frame(self, off: f64) -> Frame {
        let (u, v, n) = match self {
            SketchPlane::Top => (d3(1.0, 0.0, 0.0), d3(0.0, 1.0, 0.0), d3(0.0, 0.0, 1.0)),
            SketchPlane::Front => (d3(1.0, 0.0, 0.0), d3(0.0, 0.0, 1.0), d3(0.0, 1.0, 0.0)),
            SketchPlane::Right => (d3(0.0, 1.0, 0.0), d3(0.0, 0.0, 1.0), d3(1.0, 0.0, 0.0)),
        };
        Frame { o: n * off, u, v, n }
    }
    /// Names of the sketch axes and of the offset direction.
    fn labels(self) -> (&'static str, &'static str, &'static str) {
        match self {
            SketchPlane::Top => ("X", "Y", "Z"),
            SketchPlane::Front => ("X", "Z", "Y"),
            SketchPlane::Right => ("Y", "Z", "X"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub const ALL: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];
    pub fn name(self) -> &'static str {
        match self {
            Axis::X => t("X축", "X axis"),
            Axis::Y => t("Y축", "Y axis"),
            Axis::Z => t("Z축 (세로)", "Z axis (vertical)"),
        }
    }
    /// (axis, e1, e2) with e1 × e2 = axis.
    fn basis(self) -> (D3, D3, D3) {
        match self {
            Axis::Z => (d3(0.0, 0.0, 1.0), d3(1.0, 0.0, 0.0), d3(0.0, 1.0, 0.0)),
            Axis::X => (d3(1.0, 0.0, 0.0), d3(0.0, 1.0, 0.0), d3(0.0, 0.0, 1.0)),
            Axis::Y => (d3(0.0, 1.0, 0.0), d3(0.0, 0.0, 1.0), d3(1.0, 0.0, 0.0)),
        }
    }
}

/// A closed sketch profile. Every number is an expression.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Profile {
    Rect { cx: String, cy: String, w: String, h: String, r: String },
    Circle { cx: String, cy: String, d: String },
    Polygon { cx: String, cy: String, d: String, n: String },
    Slot { cx: String, cy: String, l: String, w: String, a: String },
    Points { pts: Vec<[String; 2]> },
}

fn s2(a: &str, b: &str) -> [String; 2] {
    [a.into(), b.into()]
}
fn s3(a: &str, b: &str, c: &str) -> [String; 3] {
    [a.into(), b.into(), c.into()]
}

impl Profile {
    fn kind(&self) -> usize {
        match self {
            Profile::Rect { .. } => 0,
            Profile::Circle { .. } => 1,
            Profile::Polygon { .. } => 2,
            Profile::Slot { .. } => 3,
            Profile::Points { .. } => 4,
        }
    }
    fn kind_name(k: usize) -> &'static str {
        match k {
            0 => t("사각형", "Rectangle"),
            1 => t("원", "Circle"),
            2 => t("정다각형", "Regular polygon"),
            3 => t("슬롯 (장공)", "Slot"),
            _ => t("점 목록 (자유 형상)", "Point list (free shape)"),
        }
    }
    fn center(&self) -> (String, String) {
        match self {
            Profile::Rect { cx, cy, .. } | Profile::Circle { cx, cy, .. } | Profile::Polygon { cx, cy, .. } | Profile::Slot { cx, cy, .. } => (cx.clone(), cy.clone()),
            Profile::Points { .. } => ("0".into(), "0".into()),
        }
    }
    fn with_kind(&self, k: usize) -> Profile {
        let (cx, cy) = self.center();
        match k {
            0 => Profile::Rect { cx, cy, w: "100".into(), h: "60".into(), r: "0".into() },
            1 => Profile::Circle { cx, cy, d: "50".into() },
            2 => Profile::Polygon { cx, cy, d: "60".into(), n: "6".into() },
            3 => Profile::Slot { cx, cy, l: "80".into(), w: "20".into(), a: "0".into() },
            _ => Profile::Points { pts: vec![s2("0", "0"), s2("100", "0"), s2("100", "30"), s2("30", "30"), s2("30", "100"), s2("0", "100")] },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FeatKind {
    /// Sketch on a plane, pushed along its normal. `cut` removes material.
    Extrude { plane: SketchPlane, off: String, prof: Profile, depth: String, both: bool, flip: bool, cut: bool, thru: bool },
    /// Round hole drilled into the material from a plane, with an optional counterbore.
    Hole { plane: SketchPlane, off: String, cx: String, cy: String, d: String, depth: String, thru: bool, flip: bool, cb_d: String, cb_depth: String },
    /// A (radius, height) profile turned around an axis.
    Revolve { axis: Axis, o: [String; 3], pts: Vec<[String; 2]>, angle: String, cut: bool },
    /// Copies of an earlier feature in a row/grid or around an axis.
    Pattern { src: u32, circular: bool, n: String, step: [String; 3], n2: String, step2: [String; 3], axis: Axis, o: [String; 3], angle: String },
    /// Mirror copy of an earlier feature across a plane.
    Mirror { src: u32, plane: SketchPlane, off: String },
}

impl FeatKind {
    pub fn type_name(&self) -> &'static str {
        match self {
            FeatKind::Extrude { cut: false, .. } => t("돌출", "Extrude"),
            FeatKind::Extrude { cut: true, .. } => t("잘라내기", "Cut"),
            FeatKind::Hole { .. } => t("구멍", "Hole"),
            FeatKind::Revolve { cut: false, .. } => t("회전", "Revolve"),
            FeatKind::Revolve { cut: true, .. } => t("회전 잘라내기", "Revolve cut"),
            FeatKind::Pattern { circular: false, .. } => t("선형 패턴", "Linear pattern"),
            FeatKind::Pattern { circular: true, .. } => t("원형 패턴", "Circular pattern"),
            FeatKind::Mirror { .. } => t("대칭 복사", "Mirror"),
        }
    }
    fn icon(&self) -> FIcon {
        match self {
            FeatKind::Extrude { cut: false, .. } => FIcon::Extrude,
            FeatKind::Extrude { cut: true, .. } => FIcon::Cut,
            FeatKind::Hole { .. } => FIcon::Hole,
            FeatKind::Revolve { .. } => FIcon::Revolve,
            FeatKind::Pattern { circular: false, .. } => FIcon::LinPattern,
            FeatKind::Pattern { circular: true, .. } => FIcon::CircPattern,
            FeatKind::Mirror { .. } => FIcon::Mirror,
        }
    }
    fn src(&self) -> Option<u32> {
        match self {
            FeatKind::Pattern { src, .. } | FeatKind::Mirror { src, .. } => Some(*src),
            _ => None,
        }
    }
    /// Every expression in the feature (for renaming parameters).
    fn exprs_mut(&mut self) -> Vec<&mut String> {
        let mut v: Vec<&mut String> = vec![];
        match self {
            FeatKind::Extrude { off, prof, depth, .. } => {
                v.push(off);
                v.push(depth);
                match prof {
                    Profile::Rect { cx, cy, w, h, r } => v.extend([cx, cy, w, h, r]),
                    Profile::Circle { cx, cy, d } => v.extend([cx, cy, d]),
                    Profile::Polygon { cx, cy, d, n } => v.extend([cx, cy, d, n]),
                    Profile::Slot { cx, cy, l, w, a } => v.extend([cx, cy, l, w, a]),
                    Profile::Points { pts } => {
                        for p in pts.iter_mut() {
                            v.extend(p.iter_mut());
                        }
                    }
                }
            }
            FeatKind::Hole { off, cx, cy, d, depth, cb_d, cb_depth, .. } => v.extend([off, cx, cy, d, depth, cb_d, cb_depth]),
            FeatKind::Revolve { o, pts, angle, .. } => {
                v.extend(o.iter_mut());
                for p in pts.iter_mut() {
                    v.extend(p.iter_mut());
                }
                v.push(angle);
            }
            FeatKind::Pattern { n, step, n2, step2, o, angle, .. } => {
                v.push(n);
                v.extend(step.iter_mut());
                v.push(n2);
                v.extend(step2.iter_mut());
                v.extend(o.iter_mut());
                v.push(angle);
            }
            FeatKind::Mirror { off, .. } => v.push(off),
        }
        v
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Feature {
    pub id: u32,
    pub name: String,
    pub kind: FeatKind,
    /// Suppressed features are kept in the timeline but not built.
    #[serde(default)]
    pub suppressed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Material {
    Steel,
    Stainless,
    Aluminium,
    Brass,
    Abs,
    Concrete,
}

impl Material {
    pub const ALL: [Material; 6] = [Material::Steel, Material::Stainless, Material::Aluminium, Material::Brass, Material::Abs, Material::Concrete];
    pub fn name(self) -> &'static str {
        match self {
            Material::Steel => t("강재 (SS275)", "Steel (SS275)"),
            Material::Stainless => t("스테인리스 (STS304)", "Stainless (STS304)"),
            Material::Aluminium => t("알루미늄 (6061)", "Aluminium (6061)"),
            Material::Brass => t("황동", "Brass"),
            Material::Abs => t("ABS 수지", "ABS plastic"),
            Material::Concrete => t("콘크리트", "Concrete"),
        }
    }
    /// kg/m³
    pub fn density(self) -> f64 {
        match self {
            Material::Steel => 7850.0,
            Material::Stainless => 7930.0,
            Material::Aluminium => 2700.0,
            Material::Brass => 8500.0,
            Material::Abs => 1050.0,
            Material::Concrete => 2400.0,
        }
    }
    /// Illustrative made-to-order price per kg (KRW), only a starting point.
    pub fn price_per_kg(self) -> f64 {
        match self {
            Material::Steel => 9_000.0,
            Material::Stainless => 24_000.0,
            Material::Aluminium => 30_000.0,
            Material::Brass => 38_000.0,
            Material::Abs => 60_000.0,
            Material::Concrete => 300.0,
        }
    }
}

fn default_color() -> [u8; 3] {
    [0x8C, 0x9A, 0xB0]
}
fn default_material() -> Material {
    Material::Steel
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartDef {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub params: Vec<Param>,
    #[serde(default)]
    pub feats: Vec<Feature>,
    #[serde(default = "default_color")]
    pub color: [u8; 3],
    #[serde(default = "default_material")]
    pub material: Material,
    #[serde(default)]
    pub note: String,
}

impl PartDef {
    fn next_feat_id(&self) -> u32 {
        self.feats.iter().map(|f| f.id).max().unwrap_or(0) + 1
    }
    pub fn rgb(&self) -> Color32 {
        Color32::from_rgb(self.color[0], self.color[1], self.color[2])
    }
}

/// File with one or more parts (`*.json`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PartFile {
    pub format: String,
    pub version: u32,
    pub parts: Vec<PartDef>,
}

fn parse_parts(bytes: &[u8]) -> Result<Vec<PartDef>, String> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    if let Ok(f) = serde_json::from_str::<PartFile>(text) {
        return Ok(f.parts);
    }
    if let Ok(v) = serde_json::from_str::<Vec<PartDef>>(text) {
        return Ok(v);
    }
    serde_json::from_str::<PartDef>(text).map(|p| vec![p]).map_err(|e| e.to_string())
}

// ===========================================================================
// Expressions: + - * / % ^, parentheses, numbers with mm/cm/m, parameters and
// a few functions (sqrt, abs, min, max, round, floor, ceil, sin, cos, tan...).
// ===========================================================================

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Id(String),
    Op(char),
}

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = vec![];
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && cs.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let st = i;
            while i < cs.len() && (cs[i].is_ascii_digit() || cs[i] == '.') {
                i += 1;
            }
            if i < cs.len() && (cs[i] == 'e' || cs[i] == 'E') {
                let sign = cs.get(i + 1).is_some_and(|d| *d == '-' || *d == '+');
                let k = if sign { i + 2 } else { i + 1 };
                if cs.get(k).is_some_and(|d| d.is_ascii_digit()) {
                    i = k;
                    while i < cs.len() && cs[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let txt: String = cs[st..i].iter().collect();
            let mut v: f64 = txt.parse().map_err(|_| format!("{} '{}'", t("잘못된 숫자", "bad number"), txt))?;
            // unit suffix right after the number
            let rest: String = cs[i..cs.len().min(i + 3)].iter().collect();
            let unit_end = |n: usize| cs.get(i + n).is_none_or(|d| !d.is_alphanumeric() && *d != '_');
            if rest.starts_with("mm") && unit_end(2) {
                i += 2;
            } else if rest.starts_with("cm") && unit_end(2) {
                v *= 10.0;
                i += 2;
            } else if rest.starts_with('m') && unit_end(1) {
                v *= 1000.0;
                i += 1;
            } else if rest.starts_with('°') {
                i += 1;
            }
            out.push(Tok::Num(v));
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let st = i;
            while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_') {
                i += 1;
            }
            out.push(Tok::Id(cs[st..i].iter().collect()));
            continue;
        }
        let op = match c {
            '×' => '*',
            '÷' => '/',
            _ => c,
        };
        if "+-*/^%(),".contains(op) {
            out.push(Tok::Op(op));
            i += 1;
            continue;
        }
        return Err(format!("{} '{}'", t("알 수 없는 문자", "unknown character"), c));
    }
    Ok(out)
}

struct Parser<'a> {
    toks: Vec<Tok>,
    i: usize,
    vars: &'a Vars,
}

impl Parser<'_> {
    fn eat(&mut self, c: char) -> bool {
        if self.toks.get(self.i) == Some(&Tok::Op(c)) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn expr(&mut self) -> Result<f64, String> {
        let mut v = self.term()?;
        loop {
            if self.eat('+') {
                v += self.term()?;
            } else if self.eat('-') {
                v -= self.term()?;
            } else {
                return Ok(v);
            }
        }
    }
    fn term(&mut self) -> Result<f64, String> {
        let mut v = self.unary()?;
        loop {
            if self.eat('*') {
                v *= self.unary()?;
            } else if self.eat('/') {
                let d = self.unary()?;
                if d == 0.0 {
                    return Err(t("0으로 나눌 수 없습니다", "division by zero").into());
                }
                v /= d;
            } else if self.eat('%') {
                let d = self.unary()?;
                if d == 0.0 {
                    return Err(t("0으로 나눌 수 없습니다", "division by zero").into());
                }
                v %= d;
            } else {
                return Ok(v);
            }
        }
    }
    fn unary(&mut self) -> Result<f64, String> {
        if self.eat('-') {
            return Ok(-self.unary()?);
        }
        if self.eat('+') {
            return self.unary();
        }
        let b = self.atom()?;
        if self.eat('^') {
            let e = self.unary()?;
            return Ok(b.powf(e));
        }
        Ok(b)
    }
    fn atom(&mut self) -> Result<f64, String> {
        match self.toks.get(self.i).cloned() {
            Some(Tok::Num(v)) => {
                self.i += 1;
                Ok(v)
            }
            Some(Tok::Op('(')) => {
                self.i += 1;
                let v = self.expr()?;
                if !self.eat(')') {
                    return Err(t("닫는 괄호 ')'가 없습니다", "missing ')'").into());
                }
                Ok(v)
            }
            Some(Tok::Id(name)) => {
                self.i += 1;
                if self.eat('(') {
                    let mut args = vec![];
                    if !self.eat(')') {
                        loop {
                            args.push(self.expr()?);
                            if self.eat(',') {
                                continue;
                            }
                            if self.eat(')') {
                                break;
                            }
                            return Err(t("함수 인자 뒤에 ')'가 필요합니다", "expected ')' after arguments").into());
                        }
                    }
                    return call(&name, &args);
                }
                if let Some(v) = self.vars.get(&name) {
                    return Ok(*v);
                }
                match name.to_lowercase().as_str() {
                    "pi" => Ok(std::f64::consts::PI),
                    _ => Err(format!("{}: {}", t("알 수 없는 이름", "unknown name"), name)),
                }
            }
            Some(Tok::Op(c)) => Err(format!("{} '{}'", t("예상하지 못한 기호", "unexpected"), c)),
            None => Err(t("수식이 비어 있거나 끝이 불완전합니다", "the formula is empty or incomplete").into()),
        }
    }
}

fn call(name: &str, a: &[f64]) -> Result<f64, String> {
    let need = |n: usize| -> Result<(), String> {
        if a.len() < n {
            Err(format!("{}: {}", name, t("인자가 부족합니다", "needs more arguments")))
        } else {
            Ok(())
        }
    };
    let lname = name.to_lowercase();
    match lname.as_str() {
        "min" | "max" => {
            need(1)?;
            let it = a.iter().copied();
            Ok(if lname == "min" { it.fold(f64::INFINITY, f64::min) } else { it.fold(f64::NEG_INFINITY, f64::max) })
        }
        "atan2" => {
            need(2)?;
            Ok(a[0].atan2(a[1]).to_degrees())
        }
        "round" if a.len() >= 2 && a[1] != 0.0 => Ok((a[0] / a[1]).round() * a[1]),
        "if" => {
            need(3)?;
            Ok(if a[0] != 0.0 { a[1] } else { a[2] })
        }
        _ => {
            need(1)?;
            let x = a[0];
            Ok(match lname.as_str() {
                "sqrt" => {
                    if x < 0.0 {
                        return Err(t("음수의 제곱근", "square root of a negative number").into());
                    }
                    x.sqrt()
                }
                "abs" => x.abs(),
                "round" => x.round(),
                "floor" => x.floor(),
                "ceil" => x.ceil(),
                "sin" => x.to_radians().sin(),
                "cos" => x.to_radians().cos(),
                "tan" => x.to_radians().tan(),
                "asin" => x.clamp(-1.0, 1.0).asin().to_degrees(),
                "acos" => x.clamp(-1.0, 1.0).acos().to_degrees(),
                "atan" => x.atan().to_degrees(),
                _ => return Err(format!("{}: {}", t("알 수 없는 함수", "unknown function"), name)),
            })
        }
    }
}

pub fn eval_expr(s: &str, vars: &Vars) -> Result<f64, String> {
    let toks = lex(s)?;
    let mut p = Parser { toks, i: 0, vars };
    let v = p.expr()?;
    if p.i < p.toks.len() {
        return Err(t("수식 뒤에 알 수 없는 내용이 있습니다", "unexpected text after the formula").into());
    }
    if !v.is_finite() {
        return Err(t("계산 결과가 유효한 숫자가 아닙니다", "the result is not a valid number").into());
    }
    Ok(v)
}

fn valid_name(s: &str) -> bool {
    let mut c = s.chars();
    match c.next() {
        Some(f) if f.is_alphabetic() || f == '_' => c.all(|x| x.is_alphanumeric() || x == '_'),
        _ => false,
    }
}

/// Evaluate parameters in order; each may use the ones above it.
pub fn eval_params(params: &[Param]) -> (Vars, Vec<Result<f64, String>>) {
    let mut vars = Vars::new();
    let mut res = vec![];
    for p in params {
        let r = if !valid_name(&p.name) {
            Err(t("이름은 글자로 시작하고 띄어쓰기가 없어야 합니다", "a name starts with a letter and has no spaces").to_string())
        } else if vars.contains_key(&p.name) {
            Err(t("같은 이름이 이미 있습니다", "this name is already used").to_string())
        } else {
            eval_expr(&p.expr, &vars)
        };
        if let Ok(v) = r {
            vars.insert(p.name.clone(), v);
        }
        res.push(r);
    }
    (vars, res)
}

/// Replace a parameter name inside a formula (whole words only).
fn rename_ident(expr: &str, old: &str, new: &str) -> String {
    let cs: Vec<char> = expr.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c.is_ascii_digit() || c == '.' {
            let st = i;
            while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '.') {
                i += 1;
            }
            out.extend(cs[st..i].iter());
        } else if c.is_alphabetic() || c == '_' {
            let st = i;
            while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_') {
                i += 1;
            }
            let w: String = cs[st..i].iter().collect();
            out.push_str(if w == old { new } else { &w });
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

pub fn fmt_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 {
        format!("{:.0}", v)
    } else {
        let s = format!("{:.3}", v);
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

// ===========================================================================
// Geometry
// ===========================================================================

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct D3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

pub const fn d3(x: f64, y: f64, z: f64) -> D3 {
    D3 { x, y, z }
}

impl D3 {
    fn dot(self, o: D3) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    fn cross(self, o: D3) -> D3 {
        d3(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
    fn len(self) -> f64 {
        self.dot(self).sqrt()
    }
    fn lerp(self, o: D3, k: f64) -> D3 {
        self + (o - self) * k
    }
    fn min(self, o: D3) -> D3 {
        d3(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }
    fn max(self, o: D3) -> D3 {
        d3(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }
    fn f(self) -> V3 {
        v3(self.x as f32, self.y as f32, self.z as f32)
    }
}

impl std::ops::Add for D3 {
    type Output = D3;
    fn add(self, o: D3) -> D3 {
        d3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl std::ops::Sub for D3 {
    type Output = D3;
    fn sub(self, o: D3) -> D3 {
        d3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl std::ops::Mul<f64> for D3 {
    type Output = D3;
    fn mul(self, k: f64) -> D3 {
        d3(self.x * k, self.y * k, self.z * k)
    }
}
impl std::ops::Neg for D3 {
    type Output = D3;
    fn neg(self) -> D3 {
        d3(-self.x, -self.y, -self.z)
    }
}

#[derive(Clone, Copy, Debug)]
struct Frame {
    o: D3,
    u: D3,
    v: D3,
    n: D3,
}

impl Frame {
    fn at(&self, a: f64, b: f64, c: f64) -> D3 {
        self.o + self.u * a + self.v * b + self.n * c
    }
}

/// Convex planar polygon of a closed solid; `tag` is the feature that made it.
#[derive(Clone, Debug)]
pub struct Poly {
    pub v: Vec<D3>,
    pub n: D3,
    pub w: f64,
    pub tag: u32,
}

impl Poly {
    fn new(v: Vec<D3>, tag: u32) -> Option<Poly> {
        if v.len() < 3 {
            return None;
        }
        // Newell's method: robust normal for any planar polygon
        let mut n = D3::default();
        for i in 0..v.len() {
            let a = v[i];
            let b = v[(i + 1) % v.len()];
            n.x += (a.y - b.y) * (a.z + b.z);
            n.y += (a.z - b.z) * (a.x + b.x);
            n.z += (a.x - b.x) * (a.y + b.y);
        }
        let l = n.len();
        if l < 1e-9 {
            return None;
        }
        let n = n * (1.0 / l);
        let w = v.iter().map(|p| n.dot(*p)).sum::<f64>() / v.len() as f64;
        Some(Poly { v, n, w, tag })
    }
    fn flip(&mut self) {
        self.v.reverse();
        self.n = -self.n;
        self.w = -self.w;
    }
}

fn volume_of(s: &[Poly]) -> f64 {
    let mut v = 0.0;
    for p in s {
        for i in 1..p.v.len().saturating_sub(1) {
            v += p.v[0].dot(p.v[i].cross(p.v[i + 1]));
        }
    }
    v / 6.0
}

fn area_of(s: &[Poly]) -> f64 {
    let mut a = 0.0;
    for p in s {
        for i in 1..p.v.len().saturating_sub(1) {
            a += (p.v[i] - p.v[0]).cross(p.v[i + 1] - p.v[0]).len();
        }
    }
    a * 0.5
}

/// Make a closed solid face outwards.
fn orient(mut s: Vec<Poly>) -> Vec<Poly> {
    if volume_of(&s) < 0.0 {
        for p in &mut s {
            p.flip();
        }
    }
    s
}

fn bbox(s: &[Poly]) -> Option<(D3, D3)> {
    let mut lo = d3(f64::MAX, f64::MAX, f64::MAX);
    let mut hi = d3(f64::MIN, f64::MIN, f64::MIN);
    for p in s {
        for q in &p.v {
            lo = lo.min(*q);
            hi = hi.max(*q);
        }
    }
    if lo.x > hi.x {
        None
    } else {
        Some((lo, hi))
    }
}

/// Affine transform p' = M p + t.
#[derive(Clone, Copy, Debug)]
struct Xf {
    m: [[f64; 3]; 3],
    t: D3,
}

impl Xf {
    fn translate(d: D3) -> Xf {
        Xf { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: d }
    }
    /// Rotation by `ang` (radians) around the line through `o` along unit `a`.
    fn rotate(a: D3, ang: f64, o: D3) -> Xf {
        let (s, c) = ang.sin_cos();
        let k = 1.0 - c;
        let m = [
            [c + a.x * a.x * k, a.x * a.y * k - a.z * s, a.x * a.z * k + a.y * s],
            [a.y * a.x * k + a.z * s, c + a.y * a.y * k, a.y * a.z * k - a.x * s],
            [a.z * a.x * k - a.y * s, a.z * a.y * k + a.x * s, c + a.z * a.z * k],
        ];
        let x = Xf { m, t: D3::default() };
        let mo = x.apply(o);
        Xf { m, t: o - mo }
    }
    /// Reflection across the plane n·p = w (n unit).
    fn mirror(n: D3, w: f64) -> Xf {
        let nn = [n.x, n.y, n.z];
        let mut m = [[0.0; 3]; 3];
        for (i, row) in m.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v = if i == j { 1.0 } else { 0.0 } - 2.0 * nn[i] * nn[j];
            }
        }
        Xf { m, t: n * (2.0 * w) }
    }
    fn apply(&self, p: D3) -> D3 {
        let m = &self.m;
        d3(
            m[0][0] * p.x + m[0][1] * p.y + m[0][2] * p.z + self.t.x,
            m[1][0] * p.x + m[1][1] * p.y + m[1][2] * p.z + self.t.y,
            m[2][0] * p.x + m[2][1] * p.y + m[2][2] * p.z + self.t.z,
        )
    }
    fn det(&self) -> f64 {
        let m = &self.m;
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    }
}

fn xform(s: &[Poly], x: &Xf, tag: u32) -> Vec<Poly> {
    let flip = x.det() < 0.0;
    s.iter()
        .filter_map(|p| {
            let mut v: Vec<D3> = p.v.iter().map(|q| x.apply(*q)).collect();
            if flip {
                v.reverse();
            }
            Poly::new(v, tag)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 2D outlines
// ---------------------------------------------------------------------------

type O2 = Vec<(f64, f64)>;

fn signed_area(o: &[(f64, f64)]) -> f64 {
    let n = o.len();
    let mut a = 0.0;
    for i in 0..n {
        let (x0, y0) = o[i];
        let (x1, y1) = o[(i + 1) % n];
        a += x0 * y1 - x1 * y0;
    }
    a * 0.5
}

fn clean(o: &[(f64, f64)]) -> O2 {
    let mut v: O2 = vec![];
    for p in o {
        if v.last().is_none_or(|q: &(f64, f64)| (q.0 - p.0).hypot(q.1 - p.1) > 1e-6) {
            v.push(*p);
        }
    }
    while v.len() > 1 {
        let (a, b) = (v[0], v[v.len() - 1]);
        if (a.0 - b.0).hypot(a.1 - b.1) <= 1e-6 {
            v.pop();
        } else {
            break;
        }
    }
    v
}

fn is_convex(o: &[(f64, f64)]) -> bool {
    let n = o.len();
    for i in 0..n {
        let a = o[i];
        let b = o[(i + 1) % n];
        let c = o[(i + 2) % n];
        let cr = (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0);
        if cr < -1e-9 {
            return false;
        }
    }
    true
}

/// Ear-clipping triangulation of a simple counter-clockwise polygon.
fn triangulate(o: &[(f64, f64)]) -> Result<Vec<[usize; 3]>, String> {
    let mut idx: Vec<usize> = (0..o.len()).collect();
    let mut tris = vec![];
    let cross = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    let inside = |p: (f64, f64), a: (f64, f64), b: (f64, f64), c: (f64, f64)| cross(a, b, p) > 1e-12 && cross(b, c, p) > 1e-12 && cross(c, a, p) > 1e-12;
    let mut guard = 0;
    while idx.len() > 3 {
        guard += 1;
        if guard > 10_000 {
            return Err(t("단면을 삼각형으로 나누지 못했습니다 (선이 서로 겹치는지 확인하세요)", "could not triangulate the profile (check for crossing lines)").into());
        }
        let n = idx.len();
        let mut cut = None;
        for i in 0..n {
            let (ia, ib, ic) = (idx[(i + n - 1) % n], idx[i], idx[(i + 1) % n]);
            let (a, b, c) = (o[ia], o[ib], o[ic]);
            if cross(a, b, c) <= 1e-12 {
                continue;
            }
            if idx.iter().any(|&k| k != ia && k != ib && k != ic && inside(o[k], a, b, c)) {
                continue;
            }
            tris.push([ia, ib, ic]);
            cut = Some(i);
            break;
        }
        match cut {
            Some(i) => {
                idx.remove(i);
            }
            None => {
                // drop a collinear vertex, otherwise give up
                let n = idx.len();
                let col = (0..n).find(|&i| cross(o[idx[(i + n - 1) % n]], o[idx[i]], o[idx[(i + 1) % n]]).abs() <= 1e-9);
                match col {
                    Some(i) => {
                        idx.remove(i);
                    }
                    None => return Err(t("단면 선이 서로 겹칩니다", "the profile crosses itself").into()),
                }
            }
        }
    }
    if idx.len() == 3 {
        tris.push([idx[0], idx[1], idx[2]]);
    }
    Ok(tris)
}

fn circle_segs(d: f64) -> usize {
    let n = (d.abs().sqrt() * 3.2).round() as usize;
    (n.div_ceil(4) * 4).clamp(16, 48)
}

fn circle_pts(cx: f64, cy: f64, d: f64) -> O2 {
    let n = circle_segs(d);
    (0..n)
        .map(|i| {
            let a = TAU * i as f64 / n as f64;
            (cx + 0.5 * d * a.cos(), cy + 0.5 * d * a.sin())
        })
        .collect()
}

fn outline(prof: &Profile, vars: &Vars) -> Result<O2, String> {
    let ev = |s: &str| eval_expr(s, vars);
    let pos = |v: f64, what: &str| -> Result<f64, String> {
        if v > 1e-6 {
            Ok(v)
        } else {
            Err(format!("{}: {}", what, t("값은 0보다 커야 합니다", "must be greater than 0")))
        }
    };
    Ok(match prof {
        Profile::Rect { cx, cy, w, h, r } => {
            let (cx, cy) = (ev(cx)?, ev(cy)?);
            let w = pos(ev(w)?, t("폭", "Width"))?;
            let h = pos(ev(h)?, t("높이", "Height"))?;
            let r = if r.trim().is_empty() { 0.0 } else { ev(r)? };
            let r = r.max(0.0).min(w.min(h) * 0.5);
            if r < 0.01 {
                vec![(cx - w / 2.0, cy - h / 2.0), (cx + w / 2.0, cy - h / 2.0), (cx + w / 2.0, cy + h / 2.0), (cx - w / 2.0, cy + h / 2.0)]
            } else {
                let seg = (circle_segs(2.0 * r) / 4).max(2);
                let corners = [
                    (cx + w / 2.0 - r, cy - h / 2.0 + r, -0.25),
                    (cx + w / 2.0 - r, cy + h / 2.0 - r, 0.0),
                    (cx - w / 2.0 + r, cy + h / 2.0 - r, 0.25),
                    (cx - w / 2.0 + r, cy - h / 2.0 + r, 0.5),
                ];
                let mut v = vec![];
                for (x, y, a0) in corners {
                    for k in 0..=seg {
                        let a = (a0 + 0.25 * k as f64 / seg as f64) * TAU;
                        v.push((x + r * a.cos(), y + r * a.sin()));
                    }
                }
                clean(&v)
            }
        }
        Profile::Circle { cx, cy, d } => circle_pts(ev(cx)?, ev(cy)?, pos(ev(d)?, t("지름", "Diameter"))?),
        Profile::Polygon { cx, cy, d, n } => {
            let (cx, cy) = (ev(cx)?, ev(cy)?);
            let d = pos(ev(d)?, t("지름", "Diameter"))?;
            let n = ev(n)?.round();
            if !(3.0..=64.0).contains(&n) {
                return Err(t("변의 수는 3~64 사이여야 합니다", "the number of sides must be 3 to 64").into());
            }
            let n = n as usize;
            let a0 = -std::f64::consts::FRAC_PI_2 + std::f64::consts::PI / n as f64;
            (0..n)
                .map(|i| {
                    let a = a0 + TAU * i as f64 / n as f64;
                    (cx + 0.5 * d * a.cos(), cy + 0.5 * d * a.sin())
                })
                .collect()
        }
        Profile::Slot { cx, cy, l, w, a } => {
            let (cx, cy) = (ev(cx)?, ev(cy)?);
            let w = pos(ev(w)?, t("폭", "Width"))?;
            let l = ev(l)?.max(w);
            let ang = ev(a)?.to_radians();
            let r = w * 0.5;
            let half = (l - w) * 0.5;
            let seg = (circle_segs(w) / 2).max(4);
            let mut v = vec![];
            for k in 0..=seg {
                let a = -std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * k as f64 / seg as f64;
                v.push((half + r * a.cos(), r * a.sin()));
            }
            for k in 0..=seg {
                let a = std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * k as f64 / seg as f64;
                v.push((-half + r * a.cos(), r * a.sin()));
            }
            let (s, c) = ang.sin_cos();
            clean(&v.into_iter().map(|(x, y)| (cx + x * c - y * s, cy + x * s + y * c)).collect::<Vec<_>>())
        }
        Profile::Points { pts } => {
            let mut v = vec![];
            for p in pts {
                v.push((ev(&p[0])?, ev(&p[1])?));
            }
            v
        }
    })
}

// ---------------------------------------------------------------------------
// Solid primitives
// ---------------------------------------------------------------------------

/// A sketch outline pushed between z0 and z1 along the frame normal.
fn prism(o: &[(f64, f64)], fr: &Frame, z0: f64, z1: f64, tag: u32) -> Result<Vec<Poly>, String> {
    let mut o = clean(o);
    if o.len() < 3 {
        return Err(t("단면 점이 3개 이상 필요합니다", "the profile needs at least 3 points").into());
    }
    let a = signed_area(&o);
    if a.abs() < 1e-6 {
        return Err(t("단면의 넓이가 0입니다", "the profile has no area").into());
    }
    if a < 0.0 {
        o.reverse();
    }
    let (z0, z1) = (z0.min(z1), z0.max(z1));
    if z1 - z0 < 1e-6 {
        return Err(t("깊이가 0입니다", "the depth is zero").into());
    }
    let n = o.len();
    let caps: Vec<Vec<usize>> = if is_convex(&o) { vec![(0..n).collect()] } else { triangulate(&o)?.into_iter().map(|t| t.to_vec()).collect() };
    let mut out = vec![];
    for c in &caps {
        out.extend(Poly::new(c.iter().map(|&i| fr.at(o[i].0, o[i].1, z1)).collect(), tag));
        out.extend(Poly::new(c.iter().rev().map(|&i| fr.at(o[i].0, o[i].1, z0)).collect(), tag));
    }
    for i in 0..n {
        let (a, b) = (o[i], o[(i + 1) % n]);
        out.extend(Poly::new(vec![fr.at(a.0, a.1, z0), fr.at(b.0, b.1, z0), fr.at(b.0, b.1, z1), fr.at(a.0, a.1, z1)], tag));
    }
    Ok(orient(out))
}

/// A (radius, height) profile turned around an axis through `o`.
fn revolve(prof: &[(f64, f64)], o: D3, axis: Axis, ang_deg: f64, tag: u32) -> Result<Vec<Poly>, String> {
    let mut p = clean(prof);
    if p.len() < 3 {
        return Err(t("단면 점이 3개 이상 필요합니다", "the profile needs at least 3 points").into());
    }
    if p.iter().any(|q| q.0 < -1e-9) {
        return Err(t("반지름은 0 이상이어야 합니다 (단면이 회전축을 넘어가면 안 됩니다)", "radii must be 0 or more (the profile may not cross the axis)").into());
    }
    let a = signed_area(&p);
    if a.abs() < 1e-6 {
        return Err(t("단면의 넓이가 0입니다", "the profile has no area").into());
    }
    if a < 0.0 {
        p.reverse();
    }
    let ang = ang_deg.clamp(0.0, 360.0);
    if ang < 0.5 {
        return Err(t("회전 각도가 너무 작습니다", "the angle is too small").into());
    }
    let full = ang > 359.99;
    let rmax = p.iter().map(|q| q.0).fold(0.0, f64::max);
    let segs_full = circle_segs(2.0 * rmax);
    let segs = if full { segs_full } else { ((segs_full as f64 * ang / 360.0).ceil() as usize).max(2) };
    let (ax, e1, e2) = axis.basis();
    let step = if full { TAU / segs as f64 } else { ang.to_radians() / segs as f64 };
    let pt = |r: f64, h: f64, k: usize| -> D3 {
        let th = step * k as f64;
        o + ax * h + (e1 * th.cos() + e2 * th.sin()) * r
    };
    let n = p.len();
    let mut out = vec![];
    for i in 0..n {
        let (pi, pj) = (p[i], p[(i + 1) % n]);
        if pi.0 < 1e-9 && pj.0 < 1e-9 {
            continue;
        }
        for k in 0..segs {
            let k1 = if full { (k + 1) % segs } else { k + 1 };
            let mut v = vec![pt(pi.0, pi.1, k), pt(pi.0, pi.1, k1), pt(pj.0, pj.1, k1), pt(pj.0, pj.1, k)];
            v.dedup_by(|a, b| (*a - *b).len() < 1e-9);
            if v.len() > 1 && (v[0] - v[v.len() - 1]).len() < 1e-9 {
                v.pop();
            }
            out.extend(Poly::new(v, tag));
        }
    }
    if !full {
        let caps: Vec<Vec<usize>> = if is_convex(&p) { vec![(0..n).collect()] } else { triangulate(&p)?.into_iter().map(|t| t.to_vec()).collect() };
        for c in caps {
            out.extend(Poly::new(c.iter().map(|&i| pt(p[i].0, p[i].1, 0)).collect(), tag));
            out.extend(Poly::new(c.iter().rev().map(|&i| pt(p[i].0, p[i].1, segs)).collect(), tag));
        }
    }
    Ok(orient(out))
}

// ===========================================================================
// CSG on polygon soups with a BSP tree (after Evan Wallace's csg.js, MIT).
// Nodes live in an arena and every walk is iterative, so deep trees are safe.
// ===========================================================================

const EPS: f64 = 1e-5;
/// Cutting tools start a hair outside the face they cut from.
const CUT_EPS: f64 = 0.01;

#[derive(Clone, Copy, Debug)]
struct Pl {
    n: D3,
    w: f64,
}

#[derive(Default)]
struct Node {
    pl: Option<Pl>,
    front: Option<usize>,
    back: Option<usize>,
    polys: Vec<Poly>,
}

fn split(pl: &Pl, p: Poly, cf: &mut Vec<Poly>, cb: &mut Vec<Poly>, f: &mut Vec<Poly>, b: &mut Vec<Poly>) {
    const COP: u8 = 0;
    const FR: u8 = 1;
    const BK: u8 = 2;
    let mut all = 0u8;
    let types: Vec<u8> = p
        .v
        .iter()
        .map(|v| {
            let d = pl.n.dot(*v) - pl.w;
            let ty = if d < -EPS {
                BK
            } else if d > EPS {
                FR
            } else {
                COP
            };
            all |= ty;
            ty
        })
        .collect();
    match all {
        COP => {
            if pl.n.dot(p.n) > 0.0 {
                cf.push(p)
            } else {
                cb.push(p)
            }
        }
        FR => f.push(p),
        BK => b.push(p),
        _ => {
            let n = p.v.len();
            let mut fv = Vec::with_capacity(n + 1);
            let mut bv = Vec::with_capacity(n + 1);
            for i in 0..n {
                let j = (i + 1) % n;
                let (ti, tj) = (types[i], types[j]);
                let (vi, vj) = (p.v[i], p.v[j]);
                if ti != BK {
                    fv.push(vi);
                }
                if ti != FR {
                    bv.push(vi);
                }
                if (ti | tj) == (FR | BK) {
                    let tt = (pl.w - pl.n.dot(vi)) / pl.n.dot(vj - vi);
                    let v = vi.lerp(vj, tt);
                    fv.push(v);
                    bv.push(v);
                }
            }
            if fv.len() >= 3 {
                f.push(Poly { v: fv, n: p.n, w: p.w, tag: p.tag });
            }
            if bv.len() >= 3 {
                b.push(Poly { v: bv, n: p.n, w: p.w, tag: p.tag });
            }
        }
    }
}

struct Bsp {
    nodes: Vec<Node>,
}

impl Bsp {
    fn new(polys: Vec<Poly>) -> Bsp {
        let mut b = Bsp { nodes: vec![Node::default()] };
        b.build(polys);
        b
    }

    fn build(&mut self, polys: Vec<Poly>) {
        let mut stack = vec![(0usize, polys)];
        while let Some((ni, polys)) = stack.pop() {
            if polys.is_empty() {
                continue;
            }
            if self.nodes[ni].pl.is_none() {
                self.nodes[ni].pl = Some(Pl { n: polys[0].n, w: polys[0].w });
            }
            let pl = self.nodes[ni].pl.unwrap();
            let (mut cf, mut cb, mut f, mut b) = (vec![], vec![], vec![], vec![]);
            for p in polys {
                split(&pl, p, &mut cf, &mut cb, &mut f, &mut b);
            }
            self.nodes[ni].polys.extend(cf);
            self.nodes[ni].polys.extend(cb);
            if !f.is_empty() {
                let fi = match self.nodes[ni].front {
                    Some(i) => i,
                    None => {
                        self.nodes.push(Node::default());
                        let i = self.nodes.len() - 1;
                        self.nodes[ni].front = Some(i);
                        i
                    }
                };
                stack.push((fi, f));
            }
            if !b.is_empty() {
                let bi = match self.nodes[ni].back {
                    Some(i) => i,
                    None => {
                        self.nodes.push(Node::default());
                        let i = self.nodes.len() - 1;
                        self.nodes[ni].back = Some(i);
                        i
                    }
                };
                stack.push((bi, b));
            }
        }
    }

    fn invert(&mut self) {
        for n in &mut self.nodes {
            for p in &mut n.polys {
                p.flip();
            }
            if let Some(pl) = &mut n.pl {
                pl.n = -pl.n;
                pl.w = -pl.w;
            }
            std::mem::swap(&mut n.front, &mut n.back);
        }
    }

    /// Remove the parts of `polys` that are inside this solid.
    fn clip_polys(&self, polys: Vec<Poly>) -> Vec<Poly> {
        let mut out = vec![];
        let mut stack = vec![(0usize, polys)];
        while let Some((ni, polys)) = stack.pop() {
            let node = &self.nodes[ni];
            let Some(pl) = node.pl else {
                out.extend(polys);
                continue;
            };
            let (mut cf, mut cb, mut f, mut b) = (vec![], vec![], vec![], vec![]);
            for p in polys {
                split(&pl, p, &mut cf, &mut cb, &mut f, &mut b);
            }
            f.extend(cf);
            b.extend(cb);
            match node.front {
                Some(fi) => stack.push((fi, f)),
                None => out.extend(f),
            }
            if let Some(bi) = node.back {
                stack.push((bi, b));
            }
        }
        out
    }

    fn clip_to(&mut self, other: &Bsp) {
        for i in 0..self.nodes.len() {
            let ps = std::mem::take(&mut self.nodes[i].polys);
            if !ps.is_empty() {
                self.nodes[i].polys = other.clip_polys(ps);
            }
        }
    }

    fn all(self) -> Vec<Poly> {
        self.nodes.into_iter().flat_map(|n| n.polys).collect()
    }
}

fn disjoint(a: &[Poly], b: &[Poly]) -> bool {
    match (bbox(a), bbox(b)) {
        (Some((alo, ahi)), Some((blo, bhi))) => alo.x > bhi.x + EPS || blo.x > ahi.x + EPS || alo.y > bhi.y + EPS || blo.y > ahi.y + EPS || alo.z > bhi.z + EPS || blo.z > ahi.z + EPS,
        _ => true,
    }
}

fn union(a: Vec<Poly>, b: Vec<Poly>) -> Vec<Poly> {
    if a.is_empty() {
        return b;
    }
    if b.is_empty() {
        return a;
    }
    if disjoint(&a, &b) {
        let mut a = a;
        a.extend(b);
        return a;
    }
    let mut a = Bsp::new(a);
    let mut b = Bsp::new(b);
    a.clip_to(&b);
    b.clip_to(&a);
    b.invert();
    b.clip_to(&a);
    b.invert();
    let bp = b.all();
    a.build(bp);
    a.all()
}

fn subtract(a: Vec<Poly>, b: Vec<Poly>) -> Vec<Poly> {
    if a.is_empty() || b.is_empty() || disjoint(&a, &b) {
        return a;
    }
    let mut a = Bsp::new(a);
    let mut b = Bsp::new(b);
    a.invert();
    a.clip_to(&b);
    b.clip_to(&a);
    b.invert();
    b.clip_to(&a);
    b.invert();
    let bp = b.all();
    a.build(bp);
    a.invert();
    a.all()
}

// ===========================================================================
// Evaluating the timeline
// ===========================================================================

type Bodies = (Vec<Vec<Poly>>, bool, Vec<Vec<D3>>);

/// Distance that surely reaches through the whole current solid.
fn reach(solid: &[Poly]) -> f64 {
    bbox(solid).map(|(lo, hi)| lo.len().max(hi.len()) + (hi - lo).len()).unwrap_or(1000.0) + 10.0
}

fn feature_bodies(f: &Feature, vars: &Vars, solid: &[Poly], tools: &HashMap<u32, (Vec<Vec<Poly>>, bool)>) -> Result<Bodies, String> {
    let ev = |s: &str| eval_expr(s, vars);
    let tag = f.id;
    let nothing = || -> String { t("먼저 돌출이나 회전으로 형상을 만드세요 (잘라낼 형상이 없습니다)", "make a solid first (nothing to cut yet)").into() };
    match &f.kind {
        FeatKind::Extrude { plane, off, prof, depth, both, flip, cut, thru } => {
            if *cut && solid.is_empty() {
                return Err(nothing());
            }
            let off = ev(off)?;
            let fr = plane.frame(off);
            let o = outline(prof, vars)?;
            let (z0, z1) = if *cut && *thru {
                let r = reach(solid) + off.abs();
                (-r, r)
            } else {
                let d = ev(depth)?;
                if d.abs() < 1e-6 {
                    return Err(t("깊이가 0입니다", "the depth is zero").into());
                }
                let dir = (if *cut { -1.0 } else { 1.0 }) * (if *flip { -1.0 } else { 1.0 });
                if *both {
                    (-d.abs() * 0.5, d.abs() * 0.5)
                } else {
                    let e = d * dir;
                    if e > 0.0 {
                        (0.0, e)
                    } else {
                        (e, 0.0)
                    }
                }
            };
            let (z0, z1) = if *cut && !*thru { (z0 - CUT_EPS, z1 + CUT_EPS) } else { (z0, z1) };
            let body = prism(&o, &fr, z0, z1, tag)?;
            let lp = vec![o.iter().map(|&(a, b)| fr.at(a, b, 0.0)).collect()];
            Ok((vec![body], *cut, lp))
        }
        FeatKind::Hole { plane, off, cx, cy, d, depth, thru, flip, cb_d, cb_depth } => {
            if solid.is_empty() {
                return Err(nothing());
            }
            let off = ev(off)?;
            let fr = plane.frame(off);
            let (cx, cy, d) = (ev(cx)?, ev(cy)?, ev(d)?);
            if d <= 1e-6 {
                return Err(t("지름은 0보다 커야 합니다", "the diameter must be greater than 0").into());
            }
            let len = if *thru {
                reach(solid) + off.abs()
            } else {
                let v = ev(depth)?;
                if v <= 1e-6 {
                    return Err(t("깊이는 0보다 커야 합니다", "the depth must be greater than 0").into());
                }
                v
            };
            // into the material = against the plane normal, unless reversed
            let span = |l: f64| if *flip { (-CUT_EPS, l) } else { (-l, CUT_EPS) };
            let (a, b) = span(len);
            let mut bodies = vec![prism(&circle_pts(cx, cy, d), &fr, a, b, tag)?];
            let mut lp: Vec<Vec<D3>> = vec![circle_pts(cx, cy, d).iter().map(|&(u, v)| fr.at(u, v, 0.0)).collect()];
            let cbd = if cb_d.trim().is_empty() { 0.0 } else { ev(cb_d)? };
            if cbd > d {
                let cbl = ev(cb_depth)?;
                if cbl > 1e-6 {
                    let (a, b) = span(cbl);
                    bodies.push(prism(&circle_pts(cx, cy, cbd), &fr, a, b, tag)?);
                    lp.push(circle_pts(cx, cy, cbd).iter().map(|&(u, v)| fr.at(u, v, 0.0)).collect());
                }
            }
            Ok((bodies, true, lp))
        }
        FeatKind::Revolve { axis, o, pts, angle, cut } => {
            if *cut && solid.is_empty() {
                return Err(nothing());
            }
            let org = d3(ev(&o[0])?, ev(&o[1])?, ev(&o[2])?);
            let mut prof = vec![];
            for p in pts {
                prof.push((ev(&p[0])?, ev(&p[1])?));
            }
            let body = revolve(&prof, org, *axis, ev(angle)?, tag)?;
            let (a, e1, _) = axis.basis();
            let lp = vec![prof.iter().map(|&(r, h)| org + a * h + e1 * r).collect()];
            Ok((vec![body], *cut, lp))
        }
        FeatKind::Pattern { src, circular, n, step, n2, step2, axis, o, angle } => {
            let (bodies, cut) = tools.get(src).ok_or_else(|| t("복사할 피처가 없거나 이 패턴보다 아래에 있습니다", "the feature to copy is missing or comes after this pattern").to_string())?;
            let cnt = ev(n)?.round();
            if !(1.0..=200.0).contains(&cnt) {
                return Err(t("개수는 1~200 사이여야 합니다", "the count must be 1 to 200").into());
            }
            let mut out = vec![];
            if !*circular {
                let s1 = d3(ev(&step[0])?, ev(&step[1])?, ev(&step[2])?);
                let c2 = if n2.trim().is_empty() { 1.0 } else { ev(n2)?.round() };
                if !(1.0..=200.0).contains(&c2) || cnt * c2 > 400.0 {
                    return Err(t("개수는 1~200, 전체 400개 이하여야 합니다", "counts must be 1 to 200 and 400 in total").into());
                }
                let s2v = if c2 > 1.0 { d3(ev(&step2[0])?, ev(&step2[1])?, ev(&step2[2])?) } else { D3::default() };
                for i in 0..cnt as usize {
                    for j in 0..c2 as usize {
                        if i == 0 && j == 0 {
                            continue;
                        }
                        let x = Xf::translate(s1 * i as f64 + s2v * j as f64);
                        for b in bodies {
                            out.push(xform(b, &x, tag));
                        }
                    }
                }
            } else {
                let org = d3(ev(&o[0])?, ev(&o[1])?, ev(&o[2])?);
                let total = ev(angle)?;
                let full = total.abs() >= 359.99;
                let st = if full {
                    360.0 / cnt
                } else if cnt > 1.0 {
                    total / (cnt - 1.0)
                } else {
                    0.0
                };
                for i in 1..cnt as usize {
                    let x = Xf::rotate(axis.basis().0, (st * i as f64).to_radians(), org);
                    for b in bodies {
                        out.push(xform(b, &x, tag));
                    }
                }
            }
            if out.is_empty() {
                return Err(t("복사본이 없습니다 (개수를 2 이상으로 하세요)", "no copies (set the count to 2 or more)").into());
            }
            Ok((out, *cut, vec![]))
        }
        FeatKind::Mirror { src, plane, off } => {
            let (bodies, cut) = tools.get(src).ok_or_else(|| t("복사할 피처가 없거나 이 피처보다 아래에 있습니다", "the feature to copy is missing or comes after this one").to_string())?;
            let off = ev(off)?;
            let fr = plane.frame(off);
            let x = Xf::mirror(fr.n, off);
            let out: Vec<Vec<Poly>> = bodies.iter().map(|b| xform(b, &x, tag)).collect();
            // show the mirror plane as a square around the copies
            let mut lp = vec![];
            let all: Vec<Poly> = out.iter().flatten().cloned().collect();
            if let Some((lo, hi)) = bbox(&all) {
                let s = (hi - lo).len().max(10.0) * 0.6;
                let c = (lo + hi) * 0.5;
                let (cu, cv) = (c.dot(fr.u), c.dot(fr.v));
                lp.push(vec![fr.at(cu - s, cv - s, 0.0), fr.at(cu + s, cv - s, 0.0), fr.at(cu + s, cv + s, 0.0), fr.at(cu - s, cv + s, 0.0)]);
            }
            Ok((out, *cut, lp))
        }
    }
}

pub struct Eval {
    pub solid: Vec<Poly>,
    pub vals: Vec<Result<f64, String>>,
    pub ferr: Vec<Option<String>>,
    pub loops: Vec<Vec<Vec<D3>>>,
}

pub fn evaluate(def: &PartDef) -> Eval {
    let (vars, vals) = eval_params(&def.params);
    let n = def.feats.len();
    let mut solid: Vec<Poly> = vec![];
    let mut tools: HashMap<u32, (Vec<Vec<Poly>>, bool)> = HashMap::new();
    let mut ferr = vec![None; n];
    let mut loops = vec![vec![]; n];
    for (i, f) in def.feats.iter().enumerate() {
        if f.suppressed {
            continue;
        }
        match feature_bodies(f, &vars, &solid, &tools) {
            Ok((bodies, cut, lp)) => {
                // copies are merged first so the part is cut or joined once
                let tool = bodies.iter().cloned().fold(vec![], union);
                solid = if cut { subtract(solid, tool) } else { union(solid, tool) };
                tools.insert(f.id, (bodies, cut));
                loops[i] = lp;
            }
            Err(e) => ferr[i] = Some(e),
        }
    }
    Eval { solid, vals, ferr, loops }
}

// ===========================================================================
// Display mesh with hard edges and silhouettes
// ===========================================================================

pub struct MFace {
    pub pts: Vec<V3>,
    pub n: V3,
    pub tag: u32,
    /// Sharp edges, always drawn.
    pub hard: Vec<[V3; 2]>,
    /// Edges between facets of one curved surface (+ the neighbour's normal), drawn on the silhouette.
    pub soft: Vec<([V3; 2], V3)>,
}

pub struct PartMesh {
    pub faces: Vec<MFace>,
    pub polys: Vec<Poly>,
    pub lo: V3,
    pub hi: V3,
    /// mm³
    pub volume: f64,
    /// mm²
    pub area: f64,
    pub vals: Vec<Result<f64, String>>,
    pub ferr: Vec<Option<String>>,
    pub loops: Vec<Vec<Vec<V3>>>,
    pub empty: bool,
}

impl PartMesh {
    pub fn size(&self) -> (f32, f32, f32) {
        if self.empty {
            return (1000.0, 1000.0, 1000.0);
        }
        ((self.hi.x - self.lo.x).max(1.0), (self.hi.y - self.lo.y).max(1.0), (self.hi.z - self.lo.z).max(1.0))
    }
    pub fn mass_kg(&self, m: Material) -> f64 {
        self.volume * 1e-9 * m.density()
    }
}

/// Facets within ~28° of each other belong to one curved surface.
const SMOOTH_COS: f64 = 0.883;

fn classify_edges(polys: &[Poly]) -> Vec<(Vec<[D3; 2]>, Vec<([D3; 2], D3)>)> {
    const TOL: f64 = 1e-3;
    struct E {
        p: usize,
        a: D3,
        dir: D3,
        len: f64,
        lo: D3,
        hi: D3,
    }
    let mut es: Vec<E> = vec![];
    for (pi, p) in polys.iter().enumerate() {
        let n = p.v.len();
        for k in 0..n {
            let (a, b) = (p.v[k], p.v[(k + 1) % n]);
            let d = b - a;
            let len = d.len();
            if len < 1e-6 {
                continue;
            }
            es.push(E { p: pi, a, dir: d * (1.0 / len), len, lo: a.min(b), hi: a.max(b) });
        }
    }
    let mut order: Vec<usize> = (0..es.len()).collect();
    order.sort_by(|&i, &j| es[i].lo.x.total_cmp(&es[j].lo.x));
    // covered stretches: (from, to, kind 0 = same plane / 1 = smooth / 2 = sharp, neighbour normal)
    let mut cov: Vec<Vec<(f64, f64, u8, D3)>> = (0..es.len()).map(|_| vec![]).collect();
    for oi in 0..order.len() {
        let i = order[oi];
        let ei = &es[i];
        for &j in &order[oi + 1..] {
            let ej = &es[j];
            if ej.lo.x > ei.hi.x + TOL {
                break;
            }
            if ej.p == ei.p || ej.lo.y > ei.hi.y + TOL || ej.hi.y < ei.lo.y - TOL || ej.lo.z > ei.hi.z + TOL || ej.hi.z < ei.lo.z - TOL {
                continue;
            }
            if ei.dir.dot(ej.dir) > -0.9999 {
                continue;
            }
            let bj = ej.a + ej.dir * ej.len;
            if (ej.a - ei.a).cross(ei.dir).len() > TOL || (bj - ei.a).cross(ei.dir).len() > TOL {
                continue;
            }
            let ta = (ej.a - ei.a).dot(ei.dir);
            let tb = (bj - ei.a).dot(ei.dir);
            let (s0, s1) = (ta.min(tb).max(0.0), ta.max(tb).min(ei.len));
            if s1 - s0 < TOL {
                continue;
            }
            let (ni, nj) = (polys[ei.p].n, polys[ej.p].n);
            let c = ni.dot(nj);
            let kind = if c > 0.99999 {
                0
            } else if c > SMOOTH_COS {
                1
            } else {
                2
            };
            cov[i].push((s0, s1, kind, nj));
            let bi = ei.a + ei.dir * ei.len;
            let ua = (ei.a - ej.a).dot(ej.dir);
            let ub = (bi - ej.a).dot(ej.dir);
            let (u0, u1) = (ua.min(ub).max(0.0), ua.max(ub).min(ej.len));
            if u1 - u0 >= TOL {
                cov[j].push((u0, u1, kind, ni));
            }
        }
    }
    let mut out: Vec<(Vec<[D3; 2]>, Vec<([D3; 2], D3)>)> = (0..polys.len()).map(|_| (vec![], vec![])).collect();
    for (i, e) in es.iter().enumerate() {
        let c = &cov[i];
        let mut bp = vec![0.0, e.len];
        for (s0, s1, _, _) in c {
            bp.push(*s0);
            bp.push(*s1);
        }
        bp.sort_by(f64::total_cmp);
        bp.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
        let mut segs: Vec<(f64, f64, u8, D3)> = vec![];
        for w in bp.windows(2) {
            let (s, e2) = (w[0], w[1]);
            if e2 - s < 1e-7 {
                continue;
            }
            let m = (s + e2) * 0.5;
            let mut k = 3u8;
            let mut nb = D3::default();
            for (s0, s1, kind, n) in c {
                if *s0 <= m && m <= *s1 && *kind < k {
                    k = *kind;
                    nb = *n;
                }
            }
            let k = if k == 3 { 2 } else { k };
            if k == 0 {
                continue;
            }
            if let Some(last) = segs.last_mut() {
                if last.2 == k && (last.1 - s).abs() < 1e-7 && (k == 2 || last.3.dot(nb) > 0.999) {
                    last.1 = e2;
                    continue;
                }
            }
            segs.push((s, e2, k, nb));
        }
        for (s, e2, k, nb) in segs {
            let seg = [e.a + e.dir * s, e.a + e.dir * e2];
            if k == 2 {
                out[e.p].0.push(seg);
            } else {
                out[e.p].1.push((seg, nb));
            }
        }
    }
    out
}

pub fn build_mesh(def: &PartDef) -> PartMesh {
    let ev = evaluate(def);
    let polys = ev.solid;
    let edges = classify_edges(&polys);
    let mut faces = Vec::with_capacity(polys.len());
    for (p, (hard, soft)) in polys.iter().zip(edges) {
        faces.push(MFace {
            pts: p.v.iter().map(|q| q.f()).collect(),
            n: p.n.f(),
            tag: p.tag,
            hard: hard.iter().map(|s| [s[0].f(), s[1].f()]).collect(),
            soft: soft.iter().map(|(s, n)| ([s[0].f(), s[1].f()], n.f())).collect(),
        });
    }
    let (lo, hi) = bbox(&polys).map(|(a, b)| (a.f(), b.f())).unwrap_or((v3(-100.0, -100.0, 0.0), v3(100.0, 100.0, 100.0)));
    PartMesh {
        empty: polys.is_empty(),
        volume: volume_of(&polys).abs(),
        area: area_of(&polys),
        faces,
        polys,
        lo,
        hi,
        vals: ev.vals,
        ferr: ev.ferr,
        loops: ev.loops.into_iter().map(|ls| ls.into_iter().map(|l| l.into_iter().map(|q| q.f()).collect()).collect()).collect(),
    }
}

// ===========================================================================
// Mesh cache (rebuilt only when a part changes)
// ===========================================================================

struct Entry {
    hash: u64,
    mesh: Rc<PartMesh>,
}

#[derive(Clone)]
pub struct PartInfo {
    pub name: String,
    pub size: (f32, f32, f32),
    pub color: Color32,
    pub material: Material,
    pub mass: f64,
}

thread_local! {
    static CACHE: RefCell<HashMap<u64, Entry>> = RefCell::new(HashMap::new());
    static INFO: RefCell<HashMap<u64, PartInfo>> = RefCell::new(HashMap::new());
}

fn def_hash(p: &PartDef) -> u64 {
    let s = serde_json::to_string(p).unwrap_or_default();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// The mesh of a part, rebuilt if the definition changed.
pub fn mesh_of(p: &PartDef) -> Rc<PartMesh> {
    let h = def_hash(p);
    if let Some(m) = CACHE.with(|c| c.borrow().get(&p.id).filter(|e| e.hash == h).map(|e| e.mesh.clone())) {
        return m;
    }
    let m = Rc::new(build_mesh(p));
    CACHE.with(|c| c.borrow_mut().insert(p.id, Entry { hash: h, mesh: m.clone() }));
    m
}

/// Last built mesh of a part (see `sync`).
pub fn cached(id: u64) -> Option<Rc<PartMesh>> {
    CACHE.with(|c| c.borrow().get(&id).map(|e| e.mesh.clone()))
}

pub fn info(id: u64) -> Option<PartInfo> {
    INFO.with(|i| i.borrow().get(&id).cloned())
}

/// Changes when the name, size, material or weight of a part does (the BOM lists them).
pub fn info_stamp() -> u64 {
    INFO.with(|i| {
        i.borrow().iter().fold(0u64, |acc, (id, p)| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (id, &p.name, p.material.name(), p.mass.to_bits(), p.size.0.to_bits(), p.size.1.to_bits(), p.size.2.to_bits()).hash(&mut h);
            acc.wrapping_add(h.finish())
        })
    })
}

pub fn part_name(id: u64) -> Option<String> {
    INFO.with(|i| i.borrow().get(&id).map(|p| p.name.clone()))
}

pub fn natural_size(id: u64) -> Option<(f32, f32, f32)> {
    INFO.with(|i| i.borrow().get(&id).map(|p| p.size))
}

/// Parts in the library as (id, name), oldest first.
pub fn library() -> Vec<(u64, String)> {
    let mut v: Vec<(u64, String)> = INFO.with(|i| i.borrow().iter().map(|(k, p)| (*k, p.name.clone())).collect());
    v.sort();
    v
}

/// Bring meshes and part names up to date. Called once per frame.
pub fn sync(parts: &[PartDef]) {
    let mut info = HashMap::new();
    for p in parts {
        let m = mesh_of(p);
        info.insert(p.id, PartInfo { name: p.name.clone(), size: m.size(), color: p.rgb(), material: p.material, mass: m.mass_kg(p.material) });
    }
    CACHE.with(|c| c.borrow_mut().retain(|id, _| parts.iter().any(|p| p.id == *id)));
    INFO.with(|i| *i.borrow_mut() = info);
}

/// BOM specification text, e.g. "600x400x20 · Steel · 35.2 kg".
pub fn spec(id: u64, w: f32, d: f32, h: f32) -> String {
    match info(id) {
        Some(p) => format!("{:.0}x{:.0}x{:.0} · {} · {:.1} kg", w, d, h, p.material.name(), p.mass),
        None => format!("{:.0}x{:.0}x{:.0}", w, d, h),
    }
}

/// Illustrative unit price for a "part:<id>" price key.
pub fn example_price(proj: &Project, key: &str) -> Option<f64> {
    let id: u64 = key.strip_prefix("part:")?.parse().ok()?;
    let def = proj.parts.iter().find(|p| p.id == id)?;
    let m = mesh_of(def);
    let kg = m.mass_kg(def.material);
    Some(((kg * def.material.price_per_kg() + 30_000.0) / 1000.0).round() * 1000.0)
}

// ===========================================================================
// Placed parts: plan and 3D geometry
// ===========================================================================

pub struct PlanFace {
    pub pts: Vec<P2>,
    pub lines: Vec<[P2; 2]>,
    pub up: f32,
}

impl PartMesh {
    fn anchor(&self) -> (f32, f32, f32) {
        ((self.lo.x + self.hi.x) * 0.5, (self.lo.y + self.hi.y) * 0.5, self.lo.z)
    }

    /// Faces seen from above, lowest first, placed at `p` with rotation `rot`.
    pub fn plan(&self, p: P2, rot: f32) -> Vec<PlanFace> {
        let (cx, cy, _) = self.anchor();
        let (s, c) = rot.sin_cos();
        let tf = |q: V3| -> P2 {
            let (x, y) = (q.x - cx, q.y - cy);
            p2(p.x + x * c - y * s, p.y + x * s + y * c)
        };
        let mut v: Vec<(f32, PlanFace)> = self
            .faces
            .iter()
            .filter(|f| f.n.z > 0.02)
            .map(|f| {
                let zc = f.pts.iter().map(|q| q.z).sum::<f32>() / f.pts.len() as f32;
                (zc, PlanFace { pts: f.pts.iter().map(|q| tf(*q)).collect(), lines: f.hard.iter().map(|l| [tf(l[0]), tf(l[1])]).collect(), up: f.n.z })
            })
            .collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v.into_iter().map(|x| x.1).collect()
    }

    /// Faces for the building 3D view.
    #[allow(clippy::too_many_arguments)]
    pub fn place_faces(&self, p: P2, rot: f32, z0: f32, id: u64, color: Color32, eye: V3, solid: u32, out: &mut Vec<Face>) {
        let (cx, cy, bz) = self.anchor();
        let (s, c) = rot.sin_cos();
        let tf = |q: V3| v3(p.x + (q.x - cx) * c - (q.y - cy) * s, p.y + (q.x - cx) * s + (q.y - cy) * c, z0 + q.z - bz);
        let rn = |n: V3| v3(n.x * c - n.y * s, n.x * s + n.y * c, n.z);
        let edge = mix(color, Color32::BLACK, 0.62);
        for f in &self.faces {
            let mut lines: Vec<[V3; 2]> = f.hard.iter().map(|l| [tf(l[0]), tf(l[1])]).collect();
            let n = rn(f.n);
            let front = n.dot(eye) > 0.0;
            for (l, nb) in &f.soft {
                if front != (rn(*nb).dot(eye) > 0.0) {
                    lines.push([tf(l[0]), tf(l[1])]);
                }
            }
            out.push(Face { pts: f.pts.iter().map(|q| tf(*q)).collect(), n, color, edge, edges: 0, id, alpha: 255, lines: Some(lines), solid, cut: false });
        }
    }
}

// ===========================================================================
// Export: STL, OBJ, glTF binary
// ===========================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fmt {
    Stl,
    Obj,
    Glb,
    Step,
}

impl Fmt {
    pub fn ext(self) -> &'static str {
        match self {
            Fmt::Stl => "stl",
            Fmt::Obj => "obj",
            Fmt::Glb => "glb",
            Fmt::Step => "step",
        }
    }
    pub fn filter(self) -> crate::platform::Filter<'static> {
        match self {
            Fmt::Stl => ("STL", &["stl"]),
            Fmt::Obj => ("Wavefront OBJ", &["obj"]),
            Fmt::Glb => ("glTF binary", &["glb"]),
            Fmt::Step => ("STEP 3D CAD", &["step", "stp"]),
        }
    }
}

struct Tri {
    v: [D3; 3],
    n: D3,
    c: [f32; 3],
}

fn poly_tris(p: &Poly, c: [f32; 3], out: &mut Vec<Tri>) {
    for i in 1..p.v.len().saturating_sub(1) {
        out.push(Tri { v: [p.v[0], p.v[i], p.v[i + 1]], n: p.n, c });
    }
}

fn srgb_to_lin(c: u8) -> f32 {
    let x = c as f32 / 255.0;
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

fn lin(c: Color32) -> [f32; 3] {
    [srgb_to_lin(c.r()), srgb_to_lin(c.g()), srgb_to_lin(c.b())]
}

pub fn stl_bytes(m: &PartMesh, name: &str) -> Vec<u8> {
    let mut tris = vec![];
    for p in &m.polys {
        poly_tris(p, [1.0; 3], &mut tris);
    }
    let mut out = Vec::with_capacity(84 + tris.len() * 50);
    let mut head = format!("PlanBOM part: {} (mm)", name.chars().filter(|c| c.is_ascii()).collect::<String>()).into_bytes();
    head.resize(80, b' ');
    out.extend_from_slice(&head);
    out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for tr in &tris {
        for v in [tr.n, tr.v[0], tr.v[1], tr.v[2]] {
            for x in [v.x, v.y, v.z] {
                out.extend_from_slice(&(x as f32).to_le_bytes());
            }
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out
}

pub fn obj_text(m: &PartMesh, name: &str) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let _ = writeln!(s, "# PlanBOM part: {}\n# units: mm, Z up", name);
    let _ = writeln!(s, "o {}", name.replace(char::is_whitespace, "_"));
    let mut vi = 1;
    for (k, p) in m.polys.iter().enumerate() {
        for v in &p.v {
            let _ = writeln!(s, "v {:.4} {:.4} {:.4}", v.x, v.y, v.z);
        }
        let _ = writeln!(s, "vn {:.6} {:.6} {:.6}", p.n.x, p.n.y, p.n.z);
        let idx: Vec<String> = (0..p.v.len()).map(|i| format!("{}//{}", vi + i, k + 1)).collect();
        let _ = writeln!(s, "f {}", idx.join(" "));
        vi += p.v.len();
    }
    s
}

/// glTF 2.0 binary (Y up, metres) with per-vertex colours.
fn glb(tris: &[Tri], name: &str) -> Vec<u8> {
    let n = tris.len() * 3;
    let mut pos: Vec<u8> = Vec::with_capacity(n * 12);
    let mut nor: Vec<u8> = Vec::with_capacity(n * 12);
    let mut col: Vec<u8> = Vec::with_capacity(n * 12);
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    // Z-up millimetres -> Y-up metres
    let conv = |v: D3| [(v.x * 0.001) as f32, (v.z * 0.001) as f32, (-v.y * 0.001) as f32];
    for tr in tris {
        let nn = [tr.n.x as f32, tr.n.z as f32, -tr.n.y as f32];
        for v in tr.v {
            let p = conv(v);
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
                pos.extend_from_slice(&p[k].to_le_bytes());
                nor.extend_from_slice(&nn[k].to_le_bytes());
                col.extend_from_slice(&tr.c[k].to_le_bytes());
            }
        }
    }
    if n == 0 {
        lo = [0.0; 3];
        hi = [0.0; 3];
    }
    let mut bin = pos;
    bin.extend_from_slice(&nor);
    bin.extend_from_slice(&col);
    let len = (n * 12) as u64;
    let json = serde_json::json!({
        "asset": { "version": "2.0", "generator": "PlanBOM" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0, "name": name }],
        "meshes": [{ "name": name, "primitives": [{ "attributes": { "POSITION": 0, "NORMAL": 1, "COLOR_0": 2 }, "material": 0, "mode": 4 }] }],
        "materials": [{ "name": "part", "pbrMetallicRoughness": { "baseColorFactor": [1.0, 1.0, 1.0, 1.0], "metallicFactor": 0.1, "roughnessFactor": 0.7 } }],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": n, "type": "VEC3", "min": lo, "max": hi },
            { "bufferView": 1, "componentType": 5126, "count": n, "type": "VEC3" },
            { "bufferView": 2, "componentType": 5126, "count": n, "type": "VEC3" }
        ],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": len, "target": 34962 },
            { "buffer": 0, "byteOffset": len, "byteLength": len, "target": 34962 },
            { "buffer": 0, "byteOffset": 2 * len, "byteLength": len, "target": 34962 }
        ],
        "buffers": [{ "byteLength": 3 * len }]
    });
    let mut js = serde_json::to_vec(&json).unwrap_or_default();
    while js.len() % 4 != 0 {
        js.push(b' ');
    }
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let total = 12 + 8 + js.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&0x4654_6C67u32.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(js.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    out.extend_from_slice(&js);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    out.extend_from_slice(&bin);
    out
}

pub fn part_glb(def: &PartDef, m: &PartMesh) -> Vec<u8> {
    let c = lin(def.rgb());
    let mut tris = vec![];
    for p in &m.polys {
        poly_tris(p, c, &mut tris);
    }
    glb(&tris, &def.name)
}

/// The building 3D view (as shown) as glTF.
pub fn faces_glb(faces: &[Face], name: &str) -> Vec<u8> {
    let mut tris = vec![];
    for f in faces {
        if f.pts.len() < 3 {
            continue;
        }
        let c = lin(f.color);
        let pts: Vec<D3> = f.pts.iter().map(|p| d3(p.x as f64, p.y as f64, p.z as f64)).collect();
        let n = d3(f.n.x as f64, f.n.y as f64, f.n.z as f64);
        for i in 1..pts.len() - 1 {
            tris.push(Tri { v: [pts[0], pts[i], pts[i + 1]], n, c });
        }
    }
    glb(&tris, name)
}

pub fn export_bytes(def: &PartDef, m: &PartMesh, fmt: Fmt) -> Vec<u8> {
    match fmt {
        Fmt::Stl => stl_bytes(m, &def.name),
        Fmt::Obj => obj_text(m, &def.name).into_bytes(),
        Fmt::Glb => part_glb(def, m),
        Fmt::Step => crate::stepout::export_mesh_step(m, &def.name).into_bytes(),
    }
}

pub(crate) fn safe_file_name(s: &str) -> String {
    let v: String = s.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    let v = v.trim_matches('_').to_string();
    if v.is_empty() {
        "part".into()
    } else {
        v
    }
}

// ===========================================================================
// Starting parts
// ===========================================================================

fn feat(id: u32, name: &str, kind: FeatKind) -> Feature {
    Feature { id, name: name.into(), kind, suppressed: false }
}

fn rect(cx: &str, cy: &str, w: &str, h: &str, r: &str) -> Profile {
    Profile::Rect { cx: cx.into(), cy: cy.into(), w: w.into(), h: h.into(), r: r.into() }
}

fn ext(plane: SketchPlane, off: &str, prof: Profile, depth: &str) -> FeatKind {
    FeatKind::Extrude { plane, off: off.into(), prof, depth: depth.into(), both: false, flip: false, cut: false, thru: false }
}

fn hole(off: &str, cx: &str, cy: &str, d: &str) -> FeatKind {
    FeatKind::Hole { plane: SketchPlane::Top, off: off.into(), cx: cx.into(), cy: cy.into(), d: d.into(), depth: "10".into(), thru: true, flip: false, cb_d: "0".into(), cb_depth: "0".into() }
}

fn grid(src: u32, n: &str, dx: &str, n2: &str, dy: &str) -> FeatKind {
    FeatKind::Pattern { src, circular: false, n: n.into(), step: s3(dx, "0", "0"), n2: n2.into(), step2: s3("0", dy, "0"), axis: Axis::Z, o: s3("0", "0", "0"), angle: "360".into() }
}

pub fn new_part(id: u64, name: &str) -> PartDef {
    PartDef {
        id,
        name: name.into(),
        params: vec![prm("W", "400", t("폭", "width")), prm("D", "300", t("깊이", "depth")), prm("H", "200", t("높이", "height"))],
        feats: vec![feat(1, t("기본 블록", "Base block"), ext(SketchPlane::Top, "0", rect("0", "0", "W", "D", "0"), "H"))],
        color: default_color(),
        material: Material::Steel,
        note: String::new(),
    }
}

/// Example library that comes with the sample project.
pub fn sample_library(next_id: &mut u64) -> Vec<PartDef> {
    let mut id = || {
        let v = *next_id;
        *next_id += 1;
        v
    };
    use SketchPlane::*;
    let flange = PartDef {
        id: id(),
        name: t("배관 플랜지 150A", "Pipe flange 150A").into(),
        params: vec![
            prm("OD", "280", t("바깥지름", "outside diameter")),
            prm("ID", "165", t("안지름 (관 바깥지름)", "bore (pipe OD)")),
            prm("T", "22", t("플랜지 두께", "flange thickness")),
            prm("HubD", "190", t("허브 지름", "hub diameter")),
            prm("HubH", "30", t("허브 높이", "hub height")),
            prm("PCD", "240", t("볼트 구멍 중심원 지름", "bolt circle diameter")),
            prm("N", "8", t("볼트 구멍 수", "number of bolt holes")),
            prm("Hd", "23", t("볼트 구멍 지름", "bolt hole diameter")),
        ],
        feats: vec![
            feat(
                1,
                t("플랜지 본체", "Flange body"),
                FeatKind::Revolve {
                    axis: Axis::Z,
                    o: s3("0", "0", "0"),
                    pts: vec![s2("ID/2", "0"), s2("OD/2", "0"), s2("OD/2", "T"), s2("HubD/2", "T"), s2("HubD/2", "T+HubH"), s2("ID/2", "T+HubH")],
                    angle: "360".into(),
                    cut: false,
                },
            ),
            feat(2, t("볼트 구멍", "Bolt hole"), hole("T", "PCD/2", "0", "Hd")),
            feat(
                3,
                t("볼트 구멍 원형 패턴", "Bolt hole circular pattern"),
                FeatKind::Pattern { src: 2, circular: true, n: "N".into(), step: s3("0", "0", "0"), n2: "1".into(), step2: s3("0", "0", "0"), axis: Axis::Z, o: s3("0", "0", "0"), angle: "360".into() },
            ),
        ],
        color: [0x8C, 0x9A, 0xB0],
        material: Material::Steel,
        note: String::new(),
    };
    let base = PartDef {
        id: id(),
        name: t("펌프 베이스 플레이트", "Pump base plate").into(),
        params: vec![
            prm("L", "900", t("길이", "length")),
            prm("B", "520", t("폭", "width")),
            prm("T", "16", t("두께", "thickness")),
            prm("E", "50", t("앵커 구멍 가장자리 거리", "anchor edge distance")),
            prm("Hd", "22", t("앵커 구멍 지름", "anchor hole diameter")),
            prm("SL", "120", t("조정 슬롯 길이", "adjusting slot length")),
            prm("SW", "24", t("조정 슬롯 폭", "adjusting slot width")),
        ],
        feats: vec![
            feat(1, t("베이스 판", "Base plate"), ext(Top, "0", rect("0", "0", "L", "B", "20"), "T")),
            feat(2, t("앵커 구멍", "Anchor hole"), hole("T", "-L/2+E", "-B/2+E", "Hd")),
            feat(3, t("앵커 구멍 패턴", "Anchor hole pattern"), grid(2, "2", "L-2*E", "2", "B-2*E")),
            feat(
                4,
                t("조정 슬롯", "Adjusting slot"),
                FeatKind::Extrude { plane: Top, off: "T".into(), prof: Profile::Slot { cx: "-L/4".into(), cy: "0".into(), l: "SL".into(), w: "SW".into(), a: "0".into() }, depth: "T".into(), both: false, flip: false, cut: true, thru: true },
            ),
            feat(5, t("슬롯 대칭 복사", "Mirror slot"), FeatKind::Mirror { src: 4, plane: Right, off: "0".into() }),
        ],
        color: [0x6E, 0x86, 0x74],
        material: Material::Steel,
        note: String::new(),
    };
    let duct = PartDef {
        id: id(),
        name: t("덕트 플랜지 400x300", "Duct flange 400x300").into(),
        params: vec![
            prm("A", "400", t("덕트 폭", "duct width")),
            prm("Bh", "300", t("덕트 높이", "duct height")),
            prm("F", "40", t("플랜지 폭", "flange width")),
            prm("T", "5", t("두께", "thickness")),
            prm("Hd", "10", t("볼트 구멍 지름", "bolt hole diameter")),
        ],
        feats: vec![
            feat(1, t("플랜지 판", "Flange plate"), ext(Top, "0", rect("0", "0", "A+2*F", "Bh+2*F", "8"), "T")),
            feat(
                2,
                t("덕트 개구부", "Duct opening"),
                FeatKind::Extrude { plane: Top, off: "T".into(), prof: rect("0", "0", "A", "Bh", "0"), depth: "T".into(), both: false, flip: false, cut: true, thru: true },
            ),
            feat(3, t("볼트 구멍", "Bolt hole"), hole("T", "-(A+F)/2", "-(Bh+F)/2", "Hd")),
            feat(4, t("볼트 구멍 패턴", "Bolt hole pattern"), grid(3, "2", "A+F", "2", "Bh+F")),
        ],
        color: [0xA8, 0xB8, 0xD0],
        material: Material::Steel,
        note: String::new(),
    };
    let support = PartDef {
        id: id(),
        name: t("배관 지지대", "Pipe support").into(),
        params: vec![
            prm("L", "240", t("바닥판 길이", "base length")),
            prm("W", "120", t("바닥판 폭", "base width")),
            prm("T", "12", t("판 두께", "plate thickness")),
            prm("H", "320", t("세움판 높이", "upright height")),
            prm("D", "114", t("배관 바깥지름", "pipe outside diameter")),
            prm("C", "24", t("구멍 위 남는 폭", "material above the pipe")),
        ],
        feats: vec![
            feat(1, t("바닥판", "Base plate"), ext(Top, "0", rect("0", "0", "L", "W", "6"), "T")),
            feat(
                2,
                t("세움판", "Upright"),
                FeatKind::Extrude { plane: Front, off: "0".into(), prof: rect("0", "T+H/2", "L*0.7", "H", "0"), depth: "T".into(), both: true, flip: false, cut: false, thru: false },
            ),
            feat(
                3,
                t("배관 구멍", "Pipe opening"),
                FeatKind::Extrude { plane: Front, off: "0".into(), prof: Profile::Circle { cx: "0".into(), cy: "T+H-D/2-C".into(), d: "D+4".into() }, depth: "T".into(), both: false, flip: false, cut: true, thru: true },
            ),
            feat(4, t("앵커 구멍", "Anchor hole"), hole("T", "-L/2+25", "0", "14")),
            feat(5, t("앵커 구멍 대칭", "Mirror anchor hole"), FeatKind::Mirror { src: 4, plane: Right, off: "0".into() }),
        ],
        color: [0xD0, 0x8A, 0x3C],
        material: Material::Steel,
        note: String::new(),
    };
    vec![flange, base, duct, support]
}

// ===========================================================================
// Part editor
// ===========================================================================

#[derive(Default)]
pub struct PartsUi {
    /// Part open in the editor.
    pub open: Option<u64>,
    /// Part used by "place" and "export" when nothing is selected.
    pub active: Option<u64>,
    /// Selected feature.
    pub sel: Option<u32>,
    pub hover: Option<u32>,
    pub cam: Option<Cam3d>,
    /// Screen rectangle of the 3D preview in the last frame.
    pub view: Option<Rect>,
    /// Scroll the left column to the selected feature's form (after picking one).
    pub scroll_to_form: bool,
    pub fit: bool,
    pub undo: Vec<PartDef>,
    pub redo: Vec<PartDef>,
    pub last_push: f64,
    pub msg: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum FIcon {
    Extrude,
    Cut,
    Hole,
    Revolve,
    LinPattern,
    CircPattern,
    Mirror,
    Undo,
    Redo,
    Export,
    Place,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NewKind {
    Extrude,
    Cut,
    Hole,
    Revolve,
    LinPattern,
    CircPattern,
    Mirror,
}

pub(crate) enum Act {
    Add(NewKind),
    Undo,
    Redo,
    Export(Fmt),
    Place,
    Switch(u64),
    NewPart,
    DupPart,
    DeletePart,
    SaveLib,
    LoadLib,
}

const INK: Color32 = Color32::from_rgb(0x3A, 0x3F, 0x47);
const ERR: Color32 = Color32::from_rgb(0xC0, 0x24, 0x24);

fn feat_icon(p: &egui::Painter, r: Rect, icon: FIcon, enabled: bool) {
    let s = r.width().min(r.height());
    let o = r.min;
    let q = |x: f32, y: f32| pos2(o.x + x * s, o.y + y * s);
    let gray = Color32::from_rgb(0xA8, 0xAE, 0xB6);
    let ink = if enabled { INK } else { gray };
    let st = Stroke::new(1.0, ink);
    let fill = |c: Color32| if enabled { c } else { Color32::from_rgb(0xE2, 0xE4, 0xE8) };
    let blue = fill(Color32::from_rgb(0xB8, 0xCC, 0xEC));
    let blue2 = fill(Color32::from_rgb(0x86, 0xA2, 0xD4));
    let accent = if enabled { Color32::from_rgb(0x2F, 0x5F, 0xD0) } else { gray };
    let green = if enabled { Color32::from_rgb(0x2E, 0x9A, 0x48) } else { gray };
    let red = if enabled { Color32::from_rgb(0xD0, 0x4A, 0x2A) } else { gray };
    let slab = |y0: f32, h: f32| {
        p.add(Shape::convex_polygon(vec![q(0.08, y0 + 0.18), q(0.3, y0), q(0.92, y0), q(0.7, y0 + 0.18)], blue, st));
        p.add(Shape::convex_polygon(vec![q(0.08, y0 + 0.18), q(0.7, y0 + 0.18), q(0.7, y0 + 0.18 + h), q(0.08, y0 + 0.18 + h)], blue2, st));
        p.add(Shape::convex_polygon(vec![q(0.7, y0 + 0.18), q(0.92, y0), q(0.92, y0 + h), q(0.7, y0 + 0.18 + h)], fill(Color32::from_rgb(0x6A, 0x86, 0xBC)), st));
    };
    match icon {
        FIcon::Extrude => {
            slab(0.5, 0.26);
            p.line_segment([q(0.5, 0.52), q(0.5, 0.14)], Stroke::new(1.6, green));
            p.add(Shape::convex_polygon(vec![q(0.5, 0.02), q(0.36, 0.2), q(0.64, 0.2)], green, Stroke::NONE));
        }
        FIcon::Cut => {
            slab(0.3, 0.42);
            p.add(Shape::convex_polygon(vec![q(0.3, 0.42), q(0.42, 0.34), q(0.66, 0.34), q(0.54, 0.42)], Color32::WHITE, Stroke::new(1.0, red)));
            p.line_segment([q(0.48, 0.0), q(0.48, 0.3)], Stroke::new(1.6, red));
        }
        FIcon::Hole => {
            slab(0.36, 0.34);
            p.add(Shape::ellipse_filled(q(0.5, 0.45), vec2(s * 0.15, s * 0.065), ink));
        }
        FIcon::Revolve => {
            p.add(Shape::ellipse_stroke(q(0.5, 0.56), vec2(s * 0.38, s * 0.16), Stroke::new(1.4, accent)));
            p.line_segment([q(0.5, 0.05), q(0.5, 0.95)], Stroke::new(1.0, ink));
            p.add(Shape::convex_polygon(vec![q(0.84, 0.48), q(0.98, 0.6), q(0.76, 0.66)], accent, Stroke::NONE));
        }
        FIcon::LinPattern => {
            for (x, y) in [(0.27, 0.3), (0.7, 0.3), (0.27, 0.72), (0.7, 0.72)] {
                p.circle(q(x, y), s * 0.13, blue2, st);
            }
        }
        FIcon::CircPattern => {
            p.circle_stroke(q(0.5, 0.5), s * 0.34, Stroke::new(0.8, gray));
            for k in 0..6 {
                let a = k as f32 * std::f32::consts::TAU / 6.0;
                p.circle(q(0.5 + 0.34 * a.cos(), 0.5 + 0.34 * a.sin()), s * 0.1, blue2, st);
            }
        }
        FIcon::Mirror => {
            p.add(Shape::convex_polygon(vec![q(0.08, 0.82), q(0.42, 0.2), q(0.42, 0.82)], blue2, st));
            p.add(Shape::convex_polygon(vec![q(0.58, 0.2), q(0.92, 0.82), q(0.58, 0.82)], blue, st));
            p.extend(Shape::dashed_line(&[q(0.5, 0.04), q(0.5, 0.96)], Stroke::new(1.0, red), 2.0, 2.0));
        }
        FIcon::Undo | FIcon::Redo => {
            let flip = icon == FIcon::Redo;
            let x = |v: f32| if flip { 1.0 - v } else { v };
            let pts: Vec<Pos2> = (0..=10)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 - i as f32 / 10.0);
                    q(x(0.55 + 0.3 * a.cos()), 0.6 - 0.3 * a.sin())
                })
                .collect();
            p.add(Shape::line(pts, Stroke::new(1.6, accent)));
            p.add(Shape::convex_polygon(vec![q(x(0.1), 0.52), q(x(0.4), 0.52), q(x(0.25), 0.78)], accent, Stroke::NONE));
        }
        FIcon::Export => {
            slab(0.4, 0.3);
            p.line_segment([q(0.42, 0.18), q(0.86, 0.18)], Stroke::new(1.6, green));
            p.add(Shape::convex_polygon(vec![q(1.0, 0.18), q(0.84, 0.05), q(0.84, 0.31)], green, Stroke::NONE));
        }
        FIcon::Place => {
            p.add(Shape::convex_polygon(vec![q(0.04, 0.74), q(0.96, 0.74), q(0.96, 0.96), q(0.04, 0.96)], fill(Color32::from_rgb(0xEE, 0xF4, 0xEC)), st));
            slab(0.3, 0.22);
            p.line_segment([q(0.5, 0.0), q(0.5, 0.24)], Stroke::new(1.6, green));
        }
    }
}

/// Toolbar button with a small icon.
fn tool_btn(ui: &mut egui::Ui, icon: FIcon, label: &str, tip: &str, enabled: bool) -> bool {
    let gal = ui.painter().layout_no_wrap(label.to_string(), theme::font(12.5), theme::TEXT);
    let (rect, resp) = ui.allocate_exact_size(vec2(gal.size().x + 32.0, 28.0), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    if enabled && resp.hovered() {
        p.rect(rect, 3.0, theme::BTN_HOVER, Stroke::new(1.0, theme::BTN_HOVER_STROKE), egui::StrokeKind::Inside);
    }
    feat_icon(p, Rect::from_min_size(rect.min + vec2(6.0, 5.0), vec2(18.0, 18.0)), icon, enabled);
    p.galley(pos2(rect.left() + 28.0, rect.center().y - gal.size().y * 0.5), gal, if enabled { theme::TEXT } else { theme::TEXT_DIM });
    resp.on_hover_text(tip).clicked() && enabled
}

/// Formula field in a 3-column grid: label | formula | value.
fn ex_row(ui: &mut egui::Ui, label: &str, s: &mut String, vars: &Vars) {
    ui.label(label);
    // fixed size: grid cells otherwise keep the first frame's narrow width
    ui.add_sized([124.0, 20.0], egui::TextEdit::singleline(s));
    match eval_expr(s, vars) {
        Ok(v) => {
            if s.trim() != fmt_num(v) {
                ui.label(RichText::new(format!("= {}", fmt_num(v))).color(theme::TEXT_DIM));
            } else {
                ui.label("");
            }
        }
        Err(e) => {
            ui.label(RichText::new(t("오류", "error")).color(ERR)).on_hover_text(e);
        }
    }
    ui.end_row();
}

fn points_table(ui: &mut egui::Ui, id: &str, pts: &mut Vec<[String; 2]>, la: &str, lb: &str) {
    let mut del = None;
    egui::Grid::new(id).num_columns(4).spacing([4.0, 2.0]).show(ui, |ui| {
        ui.label(RichText::new("#").small());
        ui.label(RichText::new(la).small());
        ui.label(RichText::new(lb).small());
        ui.label("");
        ui.end_row();
        for (i, p) in pts.iter_mut().enumerate() {
            ui.label(format!("{}", i + 1));
            ui.add_sized([96.0, 20.0], egui::TextEdit::singleline(&mut p[0]));
            ui.add_sized([96.0, 20.0], egui::TextEdit::singleline(&mut p[1]));
            if ui.small_button(t("삭제", "Del")).clicked() {
                del = Some(i);
            }
            ui.end_row();
        }
    });
    if let Some(i) = del {
        if pts.len() > 3 {
            pts.remove(i);
        }
    }
    if ui.small_button(t("+ 점 추가", "+ Add point")).clicked() {
        let last = pts.last().cloned().unwrap_or_else(|| s2("0", "0"));
        pts.push(last);
    }
}

fn src_combo(ui: &mut egui::Ui, id: &str, src: &mut u32, choices: &[(u32, String)]) {
    let cur = choices.iter().find(|c| c.0 == *src).map(|c| c.1.clone()).unwrap_or_else(|| t("(선택하세요)", "(choose)").to_string());
    egui::ComboBox::from_id_salt(id).selected_text(cur).width(190.0).show_ui(ui, |ui| {
        for (fid, name) in choices {
            ui.selectable_value(src, *fid, name);
        }
    });
}

fn plane_combo(ui: &mut egui::Ui, id: &str, plane: &mut SketchPlane) {
    egui::ComboBox::from_id_salt(id).selected_text(plane.name()).width(190.0).show_ui(ui, |ui| {
        for p in SketchPlane::ALL {
            ui.selectable_value(plane, p, p.name());
        }
    });
}

fn axis_combo(ui: &mut egui::Ui, id: &str, axis: &mut Axis) {
    egui::ComboBox::from_id_salt(id).selected_text(axis.name()).width(190.0).show_ui(ui, |ui| {
        for a in Axis::ALL {
            ui.selectable_value(axis, a, a.name());
        }
    });
}

/// Form for the selected feature.
fn feature_form(ui: &mut egui::Ui, f: &mut Feature, vars: &Vars, choices: &[(u32, String)], err: Option<&String>) {
    let fid = f.id;
    let gid = |s: &str| format!("pf_{}_{}", s, fid);
    egui::Grid::new(gid("name")).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        ui.label(t("이름", "Name"));
        ui.add(egui::TextEdit::singleline(&mut f.name).desired_width(190.0));
        ui.end_row();
        ui.label(t("종류", "Type"));
        ui.label(RichText::new(f.kind.type_name()).strong());
        ui.end_row();
    });
    match &mut f.kind {
        FeatKind::Extrude { plane, off, prof, depth, both, flip, cut, thru } => {
            ui.horizontal(|ui| {
                ui.radio_value(cut, false, t("재료 추가 (돌출)", "Add material"));
                ui.radio_value(cut, true, t("재료 제거 (잘라내기)", "Remove material"));
            });
            egui::Grid::new(gid("sk")).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label(t("스케치 평면", "Sketch plane"));
                plane_combo(ui, &gid("plane"), plane);
                ui.end_row();
                ui.label(t("단면 모양", "Profile"));
                let k = prof.kind();
                let mut nk = k;
                egui::ComboBox::from_id_salt(gid("prof")).selected_text(Profile::kind_name(k)).width(190.0).show_ui(ui, |ui| {
                    for i in 0..5 {
                        ui.selectable_value(&mut nk, i, Profile::kind_name(i));
                    }
                });
                if nk != k {
                    *prof = prof.with_kind(nk);
                }
                ui.end_row();
            });
            let (lu, lv, ln) = plane.labels();
            egui::Grid::new(gid("dims")).num_columns(3).spacing([8.0, 4.0]).show(ui, |ui| {
                ex_row(ui, &format!("{} ({})", t("평면 위치", "Plane at"), ln), off, vars);
                match prof {
                    Profile::Rect { cx, cy, w, h, r } => {
                        ex_row(ui, &format!("{} {}", t("중심", "Centre"), lu), cx, vars);
                        ex_row(ui, &format!("{} {}", t("중심", "Centre"), lv), cy, vars);
                        ex_row(ui, &format!("{} ({})", t("폭", "Width"), lu), w, vars);
                        ex_row(ui, &format!("{} ({})", t("높이", "Height"), lv), h, vars);
                        ex_row(ui, t("모서리 반지름", "Corner radius"), r, vars);
                    }
                    Profile::Circle { cx, cy, d } => {
                        ex_row(ui, &format!("{} {}", t("중심", "Centre"), lu), cx, vars);
                        ex_row(ui, &format!("{} {}", t("중심", "Centre"), lv), cy, vars);
                        ex_row(ui, t("지름", "Diameter"), d, vars);
                    }
                    Profile::Polygon { cx, cy, d, n } => {
                        ex_row(ui, &format!("{} {}", t("중심", "Centre"), lu), cx, vars);
                        ex_row(ui, &format!("{} {}", t("중심", "Centre"), lv), cy, vars);
                        ex_row(ui, t("외접원 지름", "Across corners"), d, vars);
                        ex_row(ui, t("변의 수", "Sides"), n, vars);
                    }
                    Profile::Slot { cx, cy, l, w, a } => {
                        ex_row(ui, &format!("{} {}", t("중심", "Centre"), lu), cx, vars);
                        ex_row(ui, &format!("{} {}", t("중심", "Centre"), lv), cy, vars);
                        ex_row(ui, t("전체 길이", "Overall length"), l, vars);
                        ex_row(ui, t("폭", "Width"), w, vars);
                        ex_row(ui, t("각도 (°)", "Angle (°)"), a, vars);
                    }
                    Profile::Points { .. } => {}
                }
                if !(*cut && *thru) {
                    ex_row(ui, t("깊이", "Depth"), depth, vars);
                }
            });
            if let Profile::Points { pts } = prof {
                ui.label(RichText::new(t("단면 점 (순서대로 이어집니다)", "Profile points (joined in order)")).small());
                points_table(ui, &gid("pts"), pts, lu, lv);
            }
            ui.horizontal_wrapped(|ui| {
                if *cut {
                    ui.checkbox(thru, t("관통 (전체)", "Through all"));
                }
                if !(*cut && *thru) {
                    ui.checkbox(both, t("양방향 (대칭)", "Both sides"));
                    if !*both {
                        ui.checkbox(flip, t("반대 방향", "Reverse"));
                    }
                }
            });
        }
        FeatKind::Hole { plane, off, cx, cy, d, depth, thru, flip, cb_d, cb_depth } => {
            egui::Grid::new(gid("hp")).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label(t("시작 평면", "Start plane"));
                plane_combo(ui, &gid("plane"), plane);
                ui.end_row();
            });
            let (lu, lv, ln) = plane.labels();
            egui::Grid::new(gid("hd")).num_columns(3).spacing([8.0, 4.0]).show(ui, |ui| {
                ex_row(ui, &format!("{} ({})", t("평면 위치", "Plane at"), ln), off, vars);
                ex_row(ui, &format!("{} {}", t("위치", "Position"), lu), cx, vars);
                ex_row(ui, &format!("{} {}", t("위치", "Position"), lv), cy, vars);
                ex_row(ui, t("지름", "Diameter"), d, vars);
                if !*thru {
                    ex_row(ui, t("깊이", "Depth"), depth, vars);
                }
                ex_row(ui, t("카운터보어 지름 (0=없음)", "Counterbore dia. (0 = none)"), cb_d, vars);
                ex_row(ui, t("카운터보어 깊이", "Counterbore depth"), cb_depth, vars);
            });
            ui.horizontal(|ui| {
                ui.checkbox(thru, t("관통", "Through all"));
                ui.checkbox(flip, t("반대 방향", "Reverse"));
            });
        }
        FeatKind::Revolve { axis, o, pts, angle, cut } => {
            ui.horizontal(|ui| {
                ui.radio_value(cut, false, t("재료 추가", "Add material"));
                ui.radio_value(cut, true, t("재료 제거", "Remove material"));
            });
            egui::Grid::new(gid("ra")).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label(t("회전축", "Axis"));
                axis_combo(ui, &gid("axis"), axis);
                ui.end_row();
            });
            egui::Grid::new(gid("ro")).num_columns(3).spacing([8.0, 4.0]).show(ui, |ui| {
                let [ox, oy, oz] = o;
                ex_row(ui, t("축 원점 X", "Axis origin X"), ox, vars);
                ex_row(ui, t("축 원점 Y", "Axis origin Y"), oy, vars);
                ex_row(ui, t("축 원점 Z", "Axis origin Z"), oz, vars);
                ex_row(ui, t("회전 각도 (°)", "Angle (°)"), angle, vars);
            });
            ui.label(RichText::new(t("단면 점: 반지름(축에서 거리), 축 방향 높이", "Profile points: radius (from the axis), height along the axis")).small());
            points_table(ui, &gid("rpts"), pts, t("반지름", "Radius"), t("높이", "Height"));
        }
        FeatKind::Pattern { src, circular, n, step, n2, step2, axis, o, angle } => {
            egui::Grid::new(gid("ps")).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label(t("복사할 피처", "Feature to copy"));
                src_combo(ui, &gid("src"), src, choices);
                ui.end_row();
            });
            ui.horizontal(|ui| {
                ui.radio_value(circular, false, t("선형 (줄·격자)", "Linear (row/grid)"));
                ui.radio_value(circular, true, t("원형 (축 둘레)", "Circular (around an axis)"));
            });
            if !*circular {
                egui::Grid::new(gid("pl")).num_columns(3).spacing([8.0, 4.0]).show(ui, |ui| {
                    ex_row(ui, t("개수 (방향 1)", "Count (direction 1)"), n, vars);
                    let [a, b, c] = step;
                    ex_row(ui, t("간격 X", "Spacing X"), a, vars);
                    ex_row(ui, t("간격 Y", "Spacing Y"), b, vars);
                    ex_row(ui, t("간격 Z", "Spacing Z"), c, vars);
                    ex_row(ui, t("개수 (방향 2)", "Count (direction 2)"), n2, vars);
                    let [a, b, c] = step2;
                    ex_row(ui, t("방향 2 간격 X", "Dir. 2 spacing X"), a, vars);
                    ex_row(ui, t("방향 2 간격 Y", "Dir. 2 spacing Y"), b, vars);
                    ex_row(ui, t("방향 2 간격 Z", "Dir. 2 spacing Z"), c, vars);
                });
            } else {
                egui::Grid::new(gid("pa")).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    ui.label(t("회전축", "Axis"));
                    axis_combo(ui, &gid("axis"), axis);
                    ui.end_row();
                });
                egui::Grid::new(gid("pc")).num_columns(3).spacing([8.0, 4.0]).show(ui, |ui| {
                    ex_row(ui, t("개수 (원본 포함)", "Count (with original)"), n, vars);
                    ex_row(ui, t("전체 각도 (°)", "Total angle (°)"), angle, vars);
                    let [ox, oy, oz] = o;
                    ex_row(ui, t("축 원점 X", "Axis origin X"), ox, vars);
                    ex_row(ui, t("축 원점 Y", "Axis origin Y"), oy, vars);
                    ex_row(ui, t("축 원점 Z", "Axis origin Z"), oz, vars);
                });
            }
        }
        FeatKind::Mirror { src, plane, off } => {
            egui::Grid::new(gid("ms")).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label(t("복사할 피처", "Feature to copy"));
                src_combo(ui, &gid("src"), src, choices);
                ui.end_row();
                ui.label(t("대칭 평면", "Mirror plane"));
                plane_combo(ui, &gid("plane"), plane);
                ui.end_row();
            });
            let (_, _, ln) = plane.labels();
            egui::Grid::new(gid("mo")).num_columns(3).spacing([8.0, 4.0]).show(ui, |ui| {
                ex_row(ui, &format!("{} ({})", t("평면 위치", "Plane at"), ln), off, vars);
            });
        }
    }
    if let Some(e) = err {
        ui.label(RichText::new(format!("{} {}", t("오류:", "Error:"), e)).color(ERR));
    }
}

/// Add a feature with sensible starting values next to the selected one.
pub fn add_feature(part: &mut PartDef, ps: &mut PartsUi, mesh: &PartMesh, k: NewKind) {
    let empty = mesh.empty;
    let (lo, hi) = (mesh.lo, mesh.hi);
    let (cx, cy, top) = ((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5, hi.z);
    let size = (hi.x - lo.x).min(hi.y - lo.y).max(10.0);
    let n = |v: f32| fmt_num((v as f64 * 10.0).round() / 10.0);
    let r5 = |v: f32| fmt_num(((v / 5.0).round() * 5.0).max(5.0) as f64);
    let copyable = |f: &Feature| !f.suppressed && !matches!(f.kind, FeatKind::Pattern { .. } | FeatKind::Mirror { .. });
    let last_src = part.feats.iter().rev().find(|f| copyable(f)).map(|f| f.id);
    let sel_src = ps.sel.filter(|s| part.feats.iter().any(|f| f.id == *s && copyable(f))).or(last_src);
    let id = part.next_feat_id();
    let kind = match k {
        NewKind::Extrude if empty => ext(SketchPlane::Top, "0", rect("0", "0", "200", "120", "0"), "50"),
        NewKind::Extrude => ext(SketchPlane::Top, &n(top), Profile::Circle { cx: n(cx), cy: n(cy), d: r5(size * 0.4) }, &r5(size * 0.25)),
        NewKind::Revolve if empty => FeatKind::Revolve { axis: Axis::Z, o: s3("0", "0", "0"), pts: vec![s2("0", "0"), s2("60", "0"), s2("60", "100"), s2("0", "100")], angle: "360".into(), cut: false },
        NewKind::Revolve => {
            let r = r5(size * 0.2);
            let h = r5(size * 0.3);
            FeatKind::Revolve { axis: Axis::Z, o: s3(&n(cx), &n(cy), &n(top)), pts: vec![s2("0", "0"), s2(&r, "0"), s2(&r, &h), s2("0", &h)], angle: "360".into(), cut: false }
        }
        _ if empty => {
            ps.msg = t("먼저 '돌출'이나 '회전'으로 형상을 만드세요.", "Make a solid first with Extrude or Revolve.").into();
            return;
        }
        NewKind::Cut => FeatKind::Extrude { plane: SketchPlane::Top, off: n(top), prof: rect(&n(cx), &n(cy), &r5(size * 0.4), &r5(size * 0.25), "0"), depth: r5((hi.z - lo.z) * 0.5), both: false, flip: false, cut: true, thru: false },
        NewKind::Hole => hole(&n(top), &n(cx), &n(cy), &r5(size * 0.12)),
        _ if sel_src.is_none() => {
            ps.msg = t("복사할 피처(돌출, 잘라내기, 구멍, 회전)를 먼저 만드세요.", "Make a feature to copy first (extrude, cut, hole, revolve).").into();
            return;
        }
        NewKind::LinPattern => FeatKind::Pattern {
            src: sel_src.unwrap_or(0),
            circular: false,
            n: "3".into(),
            step: s3(&r5(size * 0.25), "0", "0"),
            n2: "1".into(),
            step2: s3("0", &r5(size * 0.25), "0"),
            axis: Axis::Z,
            o: s3(&n(cx), &n(cy), "0"),
            angle: "360".into(),
        },
        NewKind::CircPattern => FeatKind::Pattern { src: sel_src.unwrap_or(0), circular: true, n: "6".into(), step: s3("0", "0", "0"), n2: "1".into(), step2: s3("0", "0", "0"), axis: Axis::Z, o: s3(&n(cx), &n(cy), "0"), angle: "360".into() },
        NewKind::Mirror => FeatKind::Mirror { src: sel_src.unwrap_or(0), plane: SketchPlane::Right, off: n(cx) },
    };
    let count = part.feats.iter().filter(|f| f.kind.type_name() == kind.type_name()).count() + 1;
    let name = format!("{} {}", kind.type_name(), count);
    let at = ps.sel.and_then(|s| part.feats.iter().position(|f| f.id == s)).map(|i| i + 1).unwrap_or(part.feats.len());
    part.feats.insert(at, Feature { id, name, kind, suppressed: false });
    ps.sel = Some(id);
    ps.scroll_to_form = true;
    ps.msg.clear();
}

fn shade(c: Color32, n: V3) -> Color32 {
    let l = v3(0.42, -0.52, 0.74);
    let l = l * (1.0 / l.len());
    let d = n.dot(l).max(0.0);
    let back = n.dot(v3(-0.3, 0.5, 0.2)).max(0.0) * 0.12;
    theme::scale(c, (0.55 + 0.45 * d + back).min(1.12))
}

fn point_in(p: Pos2, poly: &[Pos2]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn home_cam() -> Cam3d {
    Cam3d { yaw: -1.0, pitch: 0.55, target: v3(0.0, 0.0, 0.0), scale: 1.0 }
}

fn fit_cam(cam: &mut Cam3d, lo: V3, hi: V3, rect: Rect) {
    let c = (lo + hi) * 0.5;
    let (r, u) = (cam.right(), cam.up());
    let (mut x0, mut x1, mut y0, mut y1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for i in 0..8 {
        let p = v3(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z });
        let d = p - c;
        x0 = x0.min(d.dot(r));
        x1 = x1.max(d.dot(r));
        y0 = y0.min(d.dot(u));
        y1 = y1.max(d.dot(u));
    }
    let s = ((rect.width() - 90.0) / (x1 - x0).max(1.0)).min((rect.height() - 120.0) / (y1 - y0).max(1.0));
    cam.scale = s.clamp(1e-4, 200.0);
    cam.target = c + r * ((x0 + x1) * 0.5) + u * ((y0 + y1) * 0.5);
}

fn nice_step(x: f32) -> f32 {
    let p = 10f32.powf(x.max(1e-3).log10().floor());
    for m in [1.0, 2.0, 5.0, 10.0] {
        if m * p >= x {
            return m * p;
        }
    }
    10.0 * p
}

fn preview(ui: &mut egui::Ui, rect: Rect, resp: &egui::Response, part: &PartDef, ps: &mut PartsUi, mesh: &PartMesh) {
    let painter = ui.painter_at(rect);
    let mut bg = egui::Mesh::default();
    bg.colored_vertex(rect.left_top(), Color32::from_rgb(0xFB, 0xFC, 0xFE));
    bg.colored_vertex(rect.right_top(), Color32::from_rgb(0xFB, 0xFC, 0xFE));
    bg.colored_vertex(rect.right_bottom(), Color32::from_rgb(0xD9, 0xE1, 0xEB));
    bg.colored_vertex(rect.left_bottom(), Color32::from_rgb(0xD9, 0xE1, 0xEB));
    bg.add_triangle(0, 1, 2);
    bg.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(bg));
    painter.rect_stroke(rect, 0.0, Stroke::new(1.0, theme::VIEW_BORDER), egui::StrokeKind::Inside);

    let (lo, hi) = if mesh.empty { (v3(-100.0, -100.0, 0.0), v3(100.0, 100.0, 100.0)) } else { (mesh.lo, mesh.hi) };
    let mut cam = ps.cam.unwrap_or_else(home_cam);
    if ps.fit || ps.cam.is_none() {
        fit_cam(&mut cam, lo, hi, rect);
        ps.fit = false;
    }
    // orbit / pan / zoom
    let shift = ui.input(|i| i.modifiers.shift);
    if resp.dragged_by(PointerButton::Primary) && !shift {
        let d = resp.drag_delta();
        cam.yaw -= d.x * 0.008;
        cam.pitch = (cam.pitch + d.y * 0.008).clamp(-1.5, 1.55);
    } else if resp.dragged_by(PointerButton::Middle) || resp.dragged_by(PointerButton::Secondary) || (resp.dragged_by(PointerButton::Primary) && shift) {
        let d = resp.drag_delta();
        cam.target = cam.target - cam.right() * (d.x / cam.scale) + cam.up() * (d.y / cam.scale);
    }
    if let Some(hp) = resp.hover_pos() {
        let (scroll, zoom) = ui.input(|i| (i.raw_scroll_delta.y, i.zoom_delta()));
        let mut factor = zoom;
        if scroll != 0.0 {
            factor *= (scroll * 0.0018).exp();
        }
        if (factor - 1.0).abs() > 1e-4 {
            let off = hp - rect.center();
            let world = cam.target + cam.right() * (off.x / cam.scale) - cam.up() * (off.y / cam.scale);
            let ns = (cam.scale * factor).clamp(1e-4, 200.0);
            cam.scale = ns;
            cam.target = world - cam.right() * (off.x / ns) + cam.up() * (off.y / ns);
        }
    }
    if resp.double_clicked() {
        fit_cam(&mut cam, lo, hi, rect);
    }

    // ground grid under the part
    let ext_ = (hi.x - lo.x).max(hi.y - lo.y).max(50.0) * 0.75;
    let step = nice_step(ext_ / 5.0);
    let (gx, gy) = (((lo.x + hi.x) * 0.5 / step).round() * step, ((lo.y + hi.y) * 0.5 / step).round() * step);
    let half = (ext_ / step).ceil() * step;
    let gz = lo.z;
    let gc = Color32::from_rgb(0xC6, 0xCE, 0xD8);
    let mut k = -half;
    while k <= half + 0.5 * step {
        painter.line_segment([cam.project(rect, v3(gx + k, gy - half, gz)), cam.project(rect, v3(gx + k, gy + half, gz))], Stroke::new(0.7, gc));
        painter.line_segment([cam.project(rect, v3(gx - half, gy + k, gz)), cam.project(rect, v3(gx + half, gy + k, gz))], Stroke::new(0.7, gc));
        k += step;
    }

    // faces, far to near
    let eye = cam.eye();
    let mut order: Vec<(f32, usize)> = mesh
        .faces
        .iter()
        .enumerate()
        .filter(|(_, f)| f.n.dot(eye) > 1e-4)
        .map(|(i, f)| {
            let mut c = v3(0.0, 0.0, 0.0);
            for p in &f.pts {
                c = c + *p;
            }
            let c = c * (1.0 / f.pts.len() as f32);
            ((c - cam.target).dot(eye), i)
        })
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let base = part.rgb();
    let edge = Color32::from_rgb(0x1E, 0x24, 0x2C);
    let mut screen: Vec<(u32, Vec<Pos2>)> = Vec::with_capacity(order.len());
    for (_, i) in &order {
        let f = &mesh.faces[*i];
        let pts: Vec<Pos2> = f.pts.iter().map(|p| cam.project(rect, *p)).collect();
        let mut fill = shade(base, f.n);
        if ps.sel == Some(f.tag) {
            fill = mix(fill, theme::SEL, 0.38);
        } else if ps.hover == Some(f.tag) {
            fill = mix(fill, theme::HOVER, 0.22);
        }
        let mut grown = pts.clone();
        crate::view3d::dilate(&mut grown, 0.5);
        painter.add(Shape::convex_polygon(grown, fill, Stroke::NONE));
        for l in &f.hard {
            painter.line_segment([cam.project(rect, l[0]), cam.project(rect, l[1])], Stroke::new(1.1, edge));
        }
        for (l, nb) in &f.soft {
            if nb.dot(eye) <= 0.0 {
                painter.line_segment([cam.project(rect, l[0]), cam.project(rect, l[1])], Stroke::new(1.1, edge));
            }
        }
        screen.push((f.tag, pts));
    }

    // sketch of the selected feature
    if let Some(si) = ps.sel.and_then(|s| part.feats.iter().position(|f| f.id == s)) {
        if let Some(loops) = mesh.loops.get(si) {
            for lp in loops {
                let pts: Vec<Pos2> = lp.iter().map(|p| cam.project(rect, *p)).collect();
                if pts.len() >= 2 {
                    painter.add(Shape::closed_line(pts, Stroke::new(2.0, Color32::from_rgb(0xF0, 0x6A, 0x10))));
                }
            }
        }
    }

    // picking: a face selects the feature that made it
    ps.hover = None;
    if let Some(hp) = resp.hover_pos() {
        if !resp.dragged() {
            for (tag, poly) in screen.iter().rev() {
                if point_in(hp, poly) {
                    ps.hover = Some(*tag);
                    break;
                }
            }
        }
    }
    if resp.clicked() {
        ps.sel = ps.hover;
        ps.scroll_to_form = ps.sel.is_some();
    }
    if let Some(tag) = ps.hover {
        if let Some(f) = part.feats.iter().find(|f| f.id == tag) {
            resp.clone().on_hover_text_at_pointer(format!("{} ({})", f.name, f.kind.type_name()));
        }
    }

    // axis triad
    let o = pos2(rect.left() + 34.0, rect.bottom() - 34.0);
    for (dir, c, l) in [(v3(1.0, 0.0, 0.0), Color32::from_rgb(0xD0, 0x30, 0x30), "X"), (v3(0.0, 1.0, 0.0), Color32::from_rgb(0x2E, 0x9A, 0x48), "Y"), (v3(0.0, 0.0, 1.0), Color32::from_rgb(0x2F, 0x5F, 0xD0), "Z")] {
        let d = vec2(dir.dot(cam.right()), -dir.dot(cam.up())) * 22.0;
        painter.line_segment([o, o + d], Stroke::new(2.0, c));
        painter.text(o + d * 1.3, Align2::CENTER_CENTER, l, theme::font(10.5), c);
    }

    // mass properties
    let (w, d, h) = mesh.size();
    let info = if mesh.empty {
        t("형상이 없습니다. 위의 '돌출'이나 '회전'으로 시작하세요.", "No solid yet. Start with Extrude or Revolve above.").to_string()
    } else {
        format!(
            "{} {:.0} × {:.0} × {:.0} mm    {} {:.3} L    {} {:.2} kg ({})",
            t("크기", "Size"),
            w,
            d,
            h,
            t("부피", "Volume"),
            mesh.volume * 1e-6,
            t("질량", "Mass"),
            mesh.mass_kg(part.material),
            part.material.name()
        )
    };
    let gal = painter.layout_no_wrap(info, theme::font(12.0), theme::TEXT);
    let ir = Rect::from_min_size(rect.min + vec2(8.0, 8.0), gal.size()).expand2(vec2(6.0, 3.0)).translate(vec2(6.0, 3.0));
    painter.rect_filled(ir, 3.0, Color32::from_rgba_unmultiplied(255, 255, 255, 225));
    painter.galley(ir.min + vec2(6.0, 3.0), gal, theme::TEXT);

    // first error, if any
    let first_err = mesh.ferr.iter().enumerate().find_map(|(i, e)| e.as_ref().map(|e| (i, e.clone())));
    let mut y = rect.bottom() - 8.0;
    painter.text(
        pos2(rect.right() - 8.0, y),
        Align2::RIGHT_BOTTOM,
        t("드래그: 회전 · 오른쪽 드래그: 이동 · 휠: 확대 · 면 클릭: 피처 선택 · 두 번 클릭: 맞춤", "Drag: orbit · right-drag: pan · wheel: zoom · click a face: its feature · double-click: fit"),
        theme::font(11.0),
        theme::TEXT_DIM,
    );
    y -= 18.0;
    if let Some((i, e)) = first_err {
        let name = part.feats.get(i).map(|f| f.name.clone()).unwrap_or_default();
        painter.text(pos2(rect.right() - 8.0, y), Align2::RIGHT_BOTTOM, format!("{} {}: {}", t("오류 -", "Error -"), name, e), theme::font(12.0), ERR);
    } else if !ps.msg.is_empty() {
        painter.text(pos2(rect.right() - 8.0, y), Align2::RIGHT_BOTTOM, ps.msg.clone(), theme::font(12.0), Color32::from_rgb(0x9A, 0x5A, 0x00));
    }

    // view buttons
    let views: [(&str, Option<(f32, f32)>); 5] = [
        (t("등각", "Iso"), Some((-1.0, 0.55))),
        (t("위", "Top"), Some((-std::f32::consts::FRAC_PI_2, 1.55))),
        (t("앞", "Front"), Some((-std::f32::consts::FRAC_PI_2, 0.0))),
        (t("오른쪽", "Right"), Some((0.0, 0.0))),
        (t("맞춤", "Fit"), None),
    ];
    let mut x = rect.right() - 8.0;
    let mut clicked_view = None;
    for (label, v) in views.iter().rev() {
        let gw = painter.layout_no_wrap(label.to_string(), theme::font(11.5), theme::TEXT).size().x + 16.0;
        let r = Rect::from_min_size(pos2(x - gw, rect.top() + 8.0), vec2(gw, 22.0));
        x -= gw + 4.0;
        if ui.put(r, egui::Button::new(RichText::new(*label).size(11.5))).clicked() {
            clicked_view = Some(*v);
        }
    }
    match clicked_view {
        Some(Some((yaw, pitch))) => {
            cam.yaw = yaw;
            cam.pitch = pitch;
            fit_cam(&mut cam, lo, hi, rect);
        }
        Some(None) => fit_cam(&mut cam, lo, hi, rect),
        None => {}
    }
    ps.cam = Some(cam);
    ps.view = Some(rect);
}

/// A part id not used by any other part (element undo can rewind `next_id`), nor by a
/// deleted one undo can bring back.
fn fresh_part_id(app: &mut App) -> u64 {
    let mut id = app.proj.new_id();
    while app.proj.parts.iter().any(|p| p.id == id) || app.undo_stack.iter().any(|e| e.holds_part(id)) {
        id = app.proj.new_id();
    }
    id
}

impl App {
    /// Placed parts take the size of their model.
    pub fn sync_part_sizes(&mut self) {
        let mut any = false;
        for e in self.proj.elements.iter_mut() {
            if let Kind::Equip { et: EquipType::Custom(pid), w, d, h, .. } = &mut e.kind {
                if let Some((a, b, c)) = natural_size(*pid) {
                    if (*w - a).abs() > 0.01 || (*d - b).abs() > 0.01 || (*h - c).abs() > 0.01 {
                        *w = a;
                        *d = b;
                        *h = c;
                        any = true;
                    }
                }
            }
        }
        if any {
            self.changed();
        }
    }

    /// Part used by place/export: a selected placed part, else the last one edited.
    pub fn active_part(&self) -> Option<u64> {
        for id in &self.sel {
            if let Some(Element { kind: Kind::Equip { et: EquipType::Custom(pid), .. }, .. }) = self.proj.get(*id) {
                if self.proj.parts.iter().any(|p| p.id == *pid) {
                    return Some(*pid);
                }
            }
        }
        if let Some(a) = self.parts_ui.active {
            if self.proj.parts.iter().any(|p| p.id == a) {
                return Some(a);
            }
        }
        self.proj.parts.first().map(|p| p.id)
    }

    pub fn open_part(&mut self, id: u64) {
        if self.parts_ui.open != Some(id) {
            self.parts_ui.undo.clear();
            self.parts_ui.redo.clear();
        }
        self.parts_ui.open = Some(id);
        self.parts_ui.active = Some(id);
        self.parts_ui.fit = true;
        self.parts_ui.msg.clear();
        self.parts_ui.sel = self.proj.parts.iter().find(|p| p.id == id).and_then(|p| p.feats.last().map(|f| f.id));
        self.tab = Tab::Parts;
        self.tab_before_ctx = Tab::Parts;
    }

    pub fn part_new(&mut self) {
        let id = fresh_part_id(self);
        let n = self.proj.parts.len() + 1;
        self.proj.parts.push(new_part(id, &format!("{} {}", t("새 부품", "New part"), n)));
        self.dirty = true;
        self.open_part(id);
        self.status = t("새 부품을 만들었습니다. 매개변수와 피처를 바꿔 모양을 만드세요.", "New part created. Change its parameters and features to shape it.").into();
    }

    pub fn part_edit(&mut self) {
        match self.active_part() {
            Some(id) => self.open_part(id),
            None => self.part_new(),
        }
    }

    pub fn part_place(&mut self) {
        let Some(id) = self.active_part() else {
            self.status = t("배치할 부품이 없습니다. '새 부품'으로 먼저 만드세요.", "There is no part to place. Create one with New Part.").into();
            return;
        };
        self.parts_ui.open = None;
        self.parts_ui.active = Some(id);
        sync(&self.proj.parts);
        if self.maximized == Some(Pane::ThreeD) {
            self.maximized = None;
        }
        self.run(crate::ribbon::Action::Equip(EquipType::Custom(id)));
        let name = part_name(id).unwrap_or_default();
        self.status = format!("{} '{}' - {}", t("부품 배치:", "Place part:"), name, t("평면을 클릭하십시오. SPACE로 90° 회전.", "click in the plan. SPACE rotates 90°."));
    }

    pub fn part_export(&mut self, fmt: Fmt) {
        let Some(def) = self.active_part().and_then(|id| self.proj.parts.iter().find(|p| p.id == id)).cloned() else {
            self.status = t("내보낼 부품이 없습니다.", "There is no part to export.").into();
            return;
        };
        let m = mesh_of(&def);
        if m.empty {
            self.status = t("부품에 형상이 없어 내보낼 수 없습니다.", "The part has no solid to export.").into();
            return;
        }
        let bytes = export_bytes(&def, &m, fmt);
        let name = format!("{}.{}", safe_file_name(&def.name), fmt.ext());
        self.save_file(t("3D 모델 내보내기", "Export 3D model"), &name, fmt.filter(), &bytes);
    }

    /// The building as shown in the 3D view, as a glTF file.
    pub fn export_building_glb(&mut self) {
        let faces = self.build_faces();
        if faces.is_empty() {
            self.status = t("3D 뷰에 내보낼 모델이 없습니다.", "Nothing in the 3D view to export.").into();
            return;
        }
        let bytes = faces_glb(&faces, &self.proj.name);
        let name = format!("{}.glb", safe_file_name(&self.proj.name));
        self.save_file(t("건물 3D 모델 내보내기 (glTF)", "Export building 3D model (glTF)"), &name, Fmt::Glb.filter(), &bytes);
    }

    /// The project's 3D architectural and MEP model as an ISO-10303-21 STEP file.
    pub fn export_building_step(&mut self) {
        let step = crate::stepout::export_project_step(&self.proj, None);
        let name = format!("{}.step", safe_file_name(&self.proj.name));
        self.save_file(
            t("건물 3D 모델 내보내기 (STEP)", "Export building 3D model (STEP)"),
            &name,
            Fmt::Step.filter(),
            step.as_bytes(),
        );
    }

    pub fn part_import(&mut self) {
        if let Some(r) = crate::platform::pick(crate::platform::Purpose::Parts, t("부품 파일 불러오기", "Load part file"), (t("부품 파일 (.json)", "Part file (.json)"), &["json"])) {
            self.file_opened(r);
        }
    }

    pub fn import_parts(&mut self, name: &str, bytes: &[u8]) {
        match parse_parts(bytes) {
            Ok(list) if !list.is_empty() => {
                let n = list.len();
                let mut first = None;
                for mut p in list {
                    p.id = fresh_part_id(self);
                    first.get_or_insert(p.id);
                    self.proj.parts.push(p);
                }
                self.dirty = true;
                sync(&self.proj.parts);
                if let Some(id) = first {
                    self.open_part(id);
                }
                self.status = format!("{}: {} ({} {})", t("부품을 불러왔습니다", "Parts loaded"), name, n, t("개", "parts"));
            }
            Ok(_) => self.status = format!("{}: {}", t("부품 파일에 부품이 없습니다", "The part file has no parts"), name),
            Err(e) => self.status = format!("{}: {} ({})", t("부품 파일을 읽지 못했습니다", "Could not read the part file"), name, e),
        }
    }

    pub fn part_save(&mut self) {
        if self.proj.parts.is_empty() {
            self.status = t("저장할 부품이 없습니다.", "There are no parts to save.").into();
            return;
        }
        let file = PartFile { format: "planbom-parts".into(), version: 1, parts: self.proj.parts.clone() };
        match serde_json::to_string_pretty(&file) {
            Ok(s) => {
                self.save_file(t("부품 라이브러리 저장", "Save part library"), "parts.json", (t("부품 파일 (.json)", "Part file (.json)"), &["json"]), s.as_bytes());
            }
            Err(e) => self.status = e.to_string(),
        }
    }

    fn part_undo(&mut self) {
        let Some(prev) = self.parts_ui.undo.pop() else { return };
        if let Some(p) = self.proj.parts.iter_mut().find(|p| p.id == prev.id) {
            let cur = std::mem::replace(p, prev);
            self.parts_ui.redo.push(cur);
            self.dirty = true;
        }
    }

    fn part_redo(&mut self) {
        let Some(next) = self.parts_ui.redo.pop() else { return };
        if let Some(p) = self.proj.parts.iter_mut().find(|p| p.id == next.id) {
            let cur = std::mem::replace(p, next);
            self.parts_ui.undo.push(cur);
            self.dirty = true;
        }
    }

    /// Keys while the part editor is open. Returns true when it took them.
    pub fn part_keys(&mut self, ctx: &egui::Context) -> bool {
        if self.parts_ui.open.is_none() {
            return false;
        }
        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            if let egui::Event::Key { key, pressed: true, modifiers, .. } = ev {
                match key {
                    egui::Key::Z if modifiers.command && modifiers.shift => self.part_redo(),
                    egui::Key::Z if modifiers.command => self.part_undo(),
                    egui::Key::Y if modifiers.command => self.part_redo(),
                    egui::Key::S if modifiers.command => self.save_project(modifiers.shift),
                    egui::Key::Escape => self.parts_ui.sel = None,
                    _ => {}
                }
            }
        }
        true
    }

    /// Add a feature to the open part (also used by the scripted walkthrough).
    pub fn part_add_feature(&mut self, k: NewKind) {
        let Some(id) = self.parts_ui.open else { return };
        let Some(i) = self.proj.parts.iter().position(|p| p.id == id) else { return };
        let mesh = mesh_of(&self.proj.parts[i]);
        let before = self.proj.parts[i].clone();
        add_feature(&mut self.proj.parts[i], &mut self.parts_ui, &mesh, k);
        if self.proj.parts[i] != before {
            self.parts_ui.undo.push(before);
            self.parts_ui.redo.clear();
            self.dirty = true;
        }
    }

    pub(crate) fn part_act(&mut self, a: Act) {
        match a {
            Act::Add(k) => self.part_add_feature(k),
            Act::Undo => self.part_undo(),
            Act::Redo => self.part_redo(),
            Act::Export(f) => self.part_export(f),
            Act::Place => self.part_place(),
            Act::Switch(id) => self.open_part(id),
            Act::NewPart => self.part_new(),
            Act::DupPart => {
                if let Some(src) = self.parts_ui.open.and_then(|id| self.proj.parts.iter().find(|p| p.id == id)).cloned() {
                    let mut p = src;
                    p.id = fresh_part_id(self);
                    p.name = format!("{} {}", p.name, t("(사본)", "(copy)"));
                    let id = p.id;
                    self.proj.parts.push(p);
                    self.dirty = true;
                    self.open_part(id);
                }
            }
            Act::DeletePart => {
                let Some(id) = self.parts_ui.open else { return };
                let placed: Vec<u64> = self.proj.elements.iter().filter(|e| matches!(e.kind, Kind::Equip { et: EquipType::Custom(p), .. } if p == id)).map(|e| e.id).collect();
                let name = self.proj.parts.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_default();
                let q = if placed.is_empty() {
                    format!("'{}' {}", name, t("부품을 삭제할까요?", "- delete this part?"))
                } else {
                    format!("'{}' {} ({} {})", name, t("부품과 건물에 배치된 부품도 함께 삭제할까요?", "- delete the part and its copies placed in the building?"), placed.len(), t("개 배치됨", "placed"))
                };
                if !self.confirm(&q) {
                    return;
                }
                // one step: the definition comes back with the placed ones (undo-10)
                let mut snap = crate::model::ModelSnap::of(&self.proj, self.run_record.clone());
                snap.own = crate::undo::Own { put: true, parts: self.proj.parts.iter().cloned().enumerate().filter(|p| p.1.id == id).collect(), ..Default::default() };
                self.push_entry(crate::model::UndoEntry::Model(Box::new(snap)));
                self.proj.remove(&placed.into_iter().collect());
                self.proj.parts.retain(|p| p.id != id);
                self.changed();
                self.parts_ui.open = None;
                self.parts_ui.active = self.proj.parts.first().map(|p| p.id);
                self.dirty = true;
                self.status = format!("{}: {}", t("부품을 삭제했습니다", "Part deleted"), name);
            }
            Act::SaveLib => self.part_save(),
            Act::LoadLib => self.part_import(),
        }
    }

    pub fn parts_window(&mut self, ctx: &egui::Context) {
        let Some(pid) = self.parts_ui.open else { return };
        let Some(pi) = self.proj.parts.iter().position(|p| p.id == pid) else {
            self.parts_ui.open = None;
            return;
        };
        let before = self.proj.parts[pi].clone();
        let mesh = mesh_of(&before);
        let part_list: Vec<(u64, String)> = self.proj.parts.iter().map(|p| (p.id, p.name.clone())).collect();
        let now = ctx.input(|i| i.time);
        let can_undo = !self.parts_ui.undo.is_empty();
        let can_redo = !self.parts_ui.redo.is_empty();
        let mut open = true;
        let mut acts: Vec<Act> = vec![];
        let ps = &mut self.parts_ui;
        let part = &mut self.proj.parts[pi];
        let screen = ctx.screen_rect();
        // below the ribbon and options bar, above the status bar
        let size = vec2((screen.width() - 120.0).clamp(760.0, 1180.0), (screen.height() - 222.0).clamp(420.0, 720.0));
        egui::Window::new(format!("{} - {}", t("부품 모델링", "Part Modeling"), before.name))
            .id(egui::Id::new("part_editor"))
            .open(&mut open)
            .default_size(size)
            .min_width(760.0)
            .min_height(420.0)
            .default_pos(pos2((screen.width() - size.x) * 0.5, 186.0))
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                // ---- toolbar ----
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let has = !mesh.empty;
                    let tools: [(FIcon, NewKind, &str, &str, bool); 7] = [
                        (FIcon::Extrude, NewKind::Extrude, t("돌출", "Extrude"), t("스케치 단면을 밀어 재료를 붙입니다", "Push a sketch to add material"), true),
                        (FIcon::Cut, NewKind::Cut, t("잘라내기", "Cut"), t("스케치 단면으로 재료를 파냅니다", "Remove material with a sketch"), has),
                        (FIcon::Hole, NewKind::Hole, t("구멍", "Hole"), t("둥근 구멍 (관통, 깊이, 카운터보어)", "Round hole (through, blind, counterbore)"), has),
                        (FIcon::Revolve, NewKind::Revolve, t("회전", "Revolve"), t("단면을 축 둘레로 돌려 만듭니다", "Turn a profile around an axis"), true),
                        (FIcon::LinPattern, NewKind::LinPattern, t("선형 패턴", "Linear pattern"), t("피처를 줄이나 격자로 복사합니다", "Copy a feature in a row or grid"), has),
                        (FIcon::CircPattern, NewKind::CircPattern, t("원형 패턴", "Circular pattern"), t("피처를 축 둘레로 복사합니다", "Copy a feature around an axis"), has),
                        (FIcon::Mirror, NewKind::Mirror, t("대칭 복사", "Mirror"), t("피처를 평면에 대칭으로 복사합니다", "Mirror a feature across a plane"), has),
                    ];
                    for (icon, kind, label, tip, en) in tools {
                        if tool_btn(ui, icon, label, tip, en) {
                            acts.push(Act::Add(kind));
                        }
                    }
                    ui.separator();
                    if tool_btn(ui, FIcon::Undo, t("실행 취소", "Undo"), "Ctrl+Z", can_undo) {
                        acts.push(Act::Undo);
                    }
                    if tool_btn(ui, FIcon::Redo, t("다시 실행", "Redo"), "Ctrl+Y", can_redo) {
                        acts.push(Act::Redo);
                    }
                    ui.separator();
                    for (f, label, tip) in [
                        (Fmt::Stl, "STL", t("3D 프린팅용 STL (mm)", "STL for 3D printing (mm)")),
                        (Fmt::Obj, "OBJ", t("Wavefront OBJ (mm, Z 위)", "Wavefront OBJ (mm, Z up)")),
                        (Fmt::Glb, "glTF", t("glTF 2.0 바이너리 (.glb, 웹·AR 뷰어)", "glTF 2.0 binary (.glb, web and AR viewers)")),
                        (Fmt::Step, "STEP", t("ISO 10303-21 STEP 3D CAD (.step, mm)", "ISO 10303-21 STEP 3D CAD (.step, mm)")),
                    ] {
                        if tool_btn(ui, FIcon::Export, label, tip, has) {
                            acts.push(Act::Export(f));
                        }
                    }
                    ui.separator();
                    if tool_btn(ui, FIcon::Place, t("건물에 배치", "Place in building"), t("평면을 클릭해 이 부품을 배치합니다 (집계표·물량표에 포함)", "Click in the plan to place this part (counted in schedules and the BOM)"), has) {
                        acts.push(Act::Place);
                    }
                });
                ui.separator();
                let avail = ui.available_size();
                let h = (avail.y - 4.0).max(300.0);
                let (vars, vals) = eval_params(&part.params);
                ui.horizontal_top(|ui| {
                    let lw = 386.0;
                    ui.allocate_ui_with_layout(vec2(lw, h), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_width(lw);
                        ui.set_height(h);
                        egui::ScrollArea::vertical().id_salt("part_left").auto_shrink([false, false]).max_height(h).show(ui, |ui| {
                            // ---- part ----
                            egui::CollapsingHeader::new(RichText::new(t("부품", "Part")).strong()).id_salt("pe_part").default_open(true).show(ui, |ui| {
                                egui::Grid::new("pe_part_grid").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                                    ui.label(t("부품 목록", "Library"));
                                    let mut target = part.id;
                                    egui::ComboBox::from_id_salt("pe_switch").selected_text(part.name.clone()).width(220.0).show_ui(ui, |ui| {
                                        for (id, n) in &part_list {
                                            ui.selectable_value(&mut target, *id, n);
                                        }
                                    });
                                    if target != part.id {
                                        acts.push(Act::Switch(target));
                                    }
                                    ui.end_row();
                                    ui.label(t("이름", "Name"));
                                    ui.add(egui::TextEdit::singleline(&mut part.name).desired_width(220.0));
                                    ui.end_row();
                                    ui.label(t("재질", "Material"));
                                    egui::ComboBox::from_id_salt("pe_mat").selected_text(part.material.name()).width(220.0).show_ui(ui, |ui| {
                                        for m in Material::ALL {
                                            ui.selectable_value(&mut part.material, m, m.name());
                                        }
                                    });
                                    ui.end_row();
                                    ui.label(t("색상", "Colour"));
                                    egui::color_picker::color_edit_button_srgb(ui, &mut part.color);
                                    ui.end_row();
                                });
                                ui.horizontal_wrapped(|ui| {
                                    if ui.small_button(t("새 부품", "New")).clicked() {
                                        acts.push(Act::NewPart);
                                    }
                                    if ui.small_button(t("복제", "Duplicate")).clicked() {
                                        acts.push(Act::DupPart);
                                    }
                                    if ui.small_button(t("삭제", "Delete")).clicked() {
                                        acts.push(Act::DeletePart);
                                    }
                                    if ui.small_button(t("라이브러리 저장", "Save library")).clicked() {
                                        acts.push(Act::SaveLib);
                                    }
                                    if ui.small_button(t("불러오기", "Load")).clicked() {
                                        acts.push(Act::LoadLib);
                                    }
                                });
                            });
                            // ---- parameters ----
                            egui::CollapsingHeader::new(RichText::new(t("매개변수", "Parameters")).strong()).id_salt("pe_params").default_open(true).show(ui, |ui| {
                                ui.label(RichText::new(t("값 칸에 수식도 쓸 수 있습니다. 예) W/2-30, sqrt(A*B)", "Values may be formulas, e.g. W/2-30, sqrt(A*B)")).small().color(theme::TEXT_DIM));
                                let mut del = None;
                                let mut renames: Vec<(usize, String)> = vec![];
                                egui::Grid::new("pe_param_grid").num_columns(4).spacing([6.0, 3.0]).striped(true).show(ui, |ui| {
                                    ui.label(RichText::new(t("이름", "Name")).small());
                                    ui.label(RichText::new(t("값 / 수식", "Value / formula")).small());
                                    ui.label(RichText::new(t("결과", "Result")).small());
                                    ui.label("");
                                    ui.end_row();
                                    for (i, p) in part.params.iter_mut().enumerate() {
                                        let nid = ui.make_persistent_id(("pe_pname", pid, i));
                                        let mut buf = ui.data_mut(|d| d.get_temp::<String>(nid)).unwrap_or_else(|| p.name.clone());
                                        let r = ui.add_sized([78.0, 20.0], egui::TextEdit::singleline(&mut buf));
                                        if r.has_focus() {
                                            ui.data_mut(|d| d.insert_temp(nid, buf.clone()));
                                        } else {
                                            ui.data_mut(|d| d.remove::<String>(nid));
                                            if r.lost_focus() && buf != p.name {
                                                renames.push((i, buf.clone()));
                                            }
                                        }
                                        let r2 = ui.add_sized([118.0, 20.0], egui::TextEdit::singleline(&mut p.expr));
                                        if !p.note.is_empty() {
                                            r2.on_hover_text(&p.note);
                                        }
                                        match vals.get(i) {
                                            Some(Ok(v)) => {
                                                ui.label(fmt_num(*v));
                                            }
                                            Some(Err(e)) => {
                                                ui.label(RichText::new(t("오류", "error")).color(ERR)).on_hover_text(e);
                                            }
                                            None => {
                                                ui.label("");
                                            }
                                        }
                                        if ui.small_button(t("삭제", "Del")).clicked() {
                                            del = Some(i);
                                        }
                                        ui.end_row();
                                    }
                                });
                                for (i, new) in renames {
                                    let new = new.trim().to_string();
                                    let old = part.params[i].name.clone();
                                    if valid_name(&new) && !part.params.iter().any(|p| p.name == new) {
                                        for p in part.params.iter_mut() {
                                            p.expr = rename_ident(&p.expr, &old, &new);
                                        }
                                        for f in part.feats.iter_mut() {
                                            for e in f.kind.exprs_mut() {
                                                *e = rename_ident(e, &old, &new);
                                            }
                                        }
                                        part.params[i].name = new;
                                    } else {
                                        ps.msg = t("매개변수 이름은 글자로 시작하고, 다른 이름과 겹치지 않아야 합니다.", "A parameter name starts with a letter and must be unique.").into();
                                    }
                                }
                                if let Some(i) = del {
                                    part.params.remove(i);
                                }
                                if ui.button(t("+ 매개변수 추가", "+ Add parameter")).clicked() {
                                    let mut k = part.params.len() + 1;
                                    while part.params.iter().any(|p| p.name == format!("P{}", k)) {
                                        k += 1;
                                    }
                                    part.params.push(prm(&format!("P{}", k), "100", ""));
                                }
                            });
                            // ---- feature tree ----
                            egui::CollapsingHeader::new(RichText::new(t("피처 트리 (작업 순서)", "Feature tree (timeline)")).strong()).id_salt("pe_feats").default_open(true).show(ui, |ui| {
                                let mut clicked = None;
                                for (i, f) in part.feats.iter().enumerate() {
                                    let selected = ps.sel == Some(f.id);
                                    let w = ui.available_width();
                                    let (r, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click());
                                    let p = ui.painter();
                                    if selected {
                                        p.rect(r, 2.0, theme::BTN_ACTIVE, Stroke::new(1.0, theme::BTN_ACTIVE_STROKE), egui::StrokeKind::Inside);
                                    } else if resp.hovered() || ps.hover == Some(f.id) {
                                        p.rect_filled(r, 2.0, theme::BTN_HOVER);
                                    }
                                    feat_icon(p, Rect::from_min_size(r.min + vec2(4.0, 3.0), vec2(18.0, 18.0)), f.kind.icon(), !f.suppressed);
                                    let tc = if f.suppressed { theme::TEXT_DIM } else { theme::TEXT };
                                    p.text(pos2(r.left() + 28.0, r.center().y), Align2::LEFT_CENTER, format!("{}. {}", i + 1, f.name), theme::font(12.5), tc);
                                    let err = mesh.ferr.get(i).cloned().flatten();
                                    let (st, sc) = if f.suppressed {
                                        (t("억제됨", "suppressed"), theme::TEXT_DIM)
                                    } else if err.is_some() {
                                        (t("오류", "error"), ERR)
                                    } else {
                                        (f.kind.type_name(), theme::TEXT_DIM)
                                    };
                                    p.text(pos2(r.right() - 6.0, r.center().y), Align2::RIGHT_CENTER, st, theme::font(11.0), sc);
                                    let resp = match err {
                                        Some(e) => resp.on_hover_text(e),
                                        None => resp,
                                    };
                                    if resp.clicked() {
                                        clicked = Some(f.id);
                                    }
                                }
                                if let Some(c) = clicked {
                                    ps.sel = Some(c);
                                    ps.scroll_to_form = true;
                                }
                                if part.feats.is_empty() {
                                    ui.label(RichText::new(t("피처가 없습니다. 위의 '돌출'을 누르세요.", "No features yet. Press Extrude above.")).color(theme::TEXT_DIM));
                                }
                                let si = ps.sel.and_then(|s| part.feats.iter().position(|f| f.id == s));
                                ui.horizontal_wrapped(|ui| {
                                    let en = si.is_some();
                                    if ui.add_enabled(en && si != Some(0), egui::Button::new(t("위로", "Up")).small()).clicked() {
                                        if let Some(i) = si {
                                            part.feats.swap(i, i - 1);
                                        }
                                    }
                                    if ui.add_enabled(si.is_some_and(|i| i + 1 < part.feats.len()), egui::Button::new(t("아래로", "Down")).small()).clicked() {
                                        if let Some(i) = si {
                                            part.feats.swap(i, i + 1);
                                        }
                                    }
                                    let sup = si.is_some_and(|i| part.feats[i].suppressed);
                                    if ui.add_enabled(en, egui::Button::new(if sup { t("억제 해제", "Unsuppress") } else { t("억제", "Suppress") }).small()).on_hover_text(t("피처를 지우지 않고 잠시 끕니다", "Turn a feature off without deleting it")).clicked() {
                                        if let Some(i) = si {
                                            part.feats[i].suppressed = !sup;
                                        }
                                    }
                                    if ui.add_enabled(en, egui::Button::new(t("삭제", "Delete")).small()).clicked() {
                                        if let Some(i) = si {
                                            part.feats.remove(i);
                                            ps.sel = part.feats.get(i.saturating_sub(1)).map(|f| f.id);
                                        }
                                    }
                                });
                            });
                            // ---- selected feature ----
                            if let Some(si) = ps.sel.and_then(|s| part.feats.iter().position(|f| f.id == s)) {
                                let choices: Vec<(u32, String)> = part.feats[..si].iter().enumerate().map(|(i, f)| (f.id, format!("{}. {}", i + 1, f.name))).collect();
                                let err = mesh.ferr.get(si).cloned().flatten();
                                let f = &mut part.feats[si];
                                let r = egui::CollapsingHeader::new(RichText::new(format!("{}: {}", t("피처 편집", "Edit feature"), f.name)).strong()).id_salt("pe_edit").default_open(true).show(ui, |ui| {
                                    feature_form(ui, f, &vars, &choices, err.as_ref());
                                });
                                if ps.scroll_to_form {
                                    ps.scroll_to_form = false;
                                    r.header_response.scroll_to_me(Some(egui::Align::Min));
                                }
                            }
                        });
                    });
                    let pw = (ui.available_width() - 4.0).max(240.0);
                    let (rect, resp) = ui.allocate_exact_size(vec2(pw, h), Sense::click_and_drag());
                    preview(ui, rect, &resp, part, ps, &mesh);
                });
            });
        if self.proj.parts.get(pi).is_some_and(|p| *p != before) {
            let ps = &mut self.parts_ui;
            if now - ps.last_push > 0.8 || ps.undo.is_empty() {
                ps.undo.push(before);
                if ps.undo.len() > 100 {
                    ps.undo.remove(0);
                }
            }
            ps.last_push = now;
            ps.redo.clear();
            self.dirty = true;
        }
        if !open {
            self.parts_ui.open = None;
        }
        for a in acts {
            self.part_act(a);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expressions() {
        let mut v = Vars::new();
        v.insert("W".into(), 400.0);
        assert_eq!(eval_expr("W/2 - 30", &v).unwrap(), 170.0);
        assert_eq!(eval_expr("2^3*2", &v).unwrap(), 16.0);
        assert_eq!(eval_expr("1.5m + 20cm", &v).unwrap(), 1700.0);
        assert!((eval_expr("sqrt(16) + max(1, 5, 3)", &v).unwrap() - 9.0).abs() < 1e-9);
        assert!(eval_expr("Q + 1", &v).is_err());
        assert!(eval_expr("(1 + 2", &v).is_err());
        assert_eq!(rename_ident("W/2 + Wx + 10mm", "W", "폭"), "폭/2 + Wx + 10mm");
    }

    #[test]
    fn box_volume_and_cuts() {
        let mut p = new_part(1, "box");
        let m = build_mesh(&p);
        assert!((m.volume - 400.0 * 300.0 * 200.0).abs() < 1.0, "{}", m.volume);
        // through cut 100x100
        p.feats.push(feat(2, "cut", FeatKind::Extrude { plane: SketchPlane::Top, off: "H".into(), prof: rect("0", "0", "100", "100", "0"), depth: "10".into(), both: false, flip: false, cut: true, thru: true }));
        let m = build_mesh(&p);
        let want = 400.0 * 300.0 * 200.0 - 100.0 * 100.0 * 200.0;
        assert!((m.volume - want).abs() / want < 1e-6, "{} vs {}", m.volume, want);
        // a boss on top, touching the block
        p.feats.push(feat(3, "boss", ext(SketchPlane::Top, "H", rect("150", "0", "50", "50", "0"), "40")));
        let m = build_mesh(&p);
        assert!((m.volume - (want + 50.0 * 50.0 * 40.0)).abs() < 1.0, "{}", m.volume);
        assert!(m.ferr.iter().all(|e| e.is_none()));
        // the boss's top square is outlined by four hard edges
        let top: Vec<&MFace> = m.faces.iter().filter(|f| f.n.z > 0.99 && f.pts.iter().all(|q| (q.z - 240.0).abs() < 1e-3)).collect();
        let hard: usize = top.iter().map(|f| f.hard.len()).sum();
        assert!(hard >= 4, "{}", hard);
    }

    #[test]
    fn sample_parts_build() {
        let mut id = 1;
        for p in sample_library(&mut id) {
            let m = build_mesh(&p);
            assert!(!m.empty, "{}", p.name);
            assert!(m.ferr.iter().all(|e| e.is_none()), "{}: {:?}", p.name, m.ferr);
            assert!(m.volume > 0.0);
            assert!(m.faces.iter().any(|f| !f.hard.is_empty()));
        }
        let lib = sample_library(&mut id);
        // flange: rings minus bolt holes, against the exact value within 1 %
        let m = build_mesh(&lib[0]);
        let ring = |a: f64, b: f64, h: f64| std::f64::consts::PI * (b * b - a * a) / 4.0 * h;
        let exact = ring(165.0, 280.0, 22.0) + ring(165.0, 190.0, 30.0) - 8.0 * std::f64::consts::PI * 23.0 * 23.0 / 4.0 * 22.0;
        assert!((m.volume - exact).abs() / exact < 0.01, "{} vs {}", m.volume, exact);
        let (w, d, h) = m.size();
        assert!((w - 280.0).abs() < 1.0 && (d - 280.0).abs() < 2.0 && (h - 52.0).abs() < 0.1, "{w} {d} {h}");
        // base plate: plate minus 4 holes and 2 slots
        let m = build_mesh(&lib[1]);
        let r = 20.0f64;
        let plate = (900.0 * 520.0 - (4.0 - std::f64::consts::PI) * r * r) * 16.0;
        let holes = 4.0 * std::f64::consts::PI * 11.0 * 11.0 * 16.0;
        let slots = 2.0 * ((120.0 - 24.0) * 24.0 + std::f64::consts::PI * 12.0 * 12.0) * 16.0;
        let exact = plate - holes - slots;
        assert!((m.volume - exact).abs() / exact < 0.01, "{} vs {}", m.volume, exact);
    }

    #[test]
    fn exports() {
        let mut id = 1;
        let lib = sample_library(&mut id);
        let m = build_mesh(&lib[1]);
        let stl = stl_bytes(&m, "x");
        let n = u32::from_le_bytes([stl[80], stl[81], stl[82], stl[83]]) as usize;
        assert_eq!(stl.len(), 84 + 50 * n);
        let g = part_glb(&lib[1], &m);
        assert_eq!(&g[0..4], b"glTF");
        assert_eq!(u32::from_le_bytes([g[8], g[9], g[10], g[11]]) as usize, g.len());
        assert!(obj_text(&m, "x").contains("\nf "));
        let back = parse_parts(serde_json::to_string(&PartFile { format: "planbom-parts".into(), version: 1, parts: lib.clone() }).unwrap().as_bytes()).unwrap();
        assert_eq!(back, lib);
    }
}
