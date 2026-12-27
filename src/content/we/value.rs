//! Valores de cena que podem vir de propriedades do usuário, animações ou scripts.

use super::assets::{num, nums, vec3};
use crate::audio::BINS;
use serde_json::{Map, Value};
use std::{collections::HashMap, rc::Rc};

pub struct Env {
    pub props: Map<String, Value>,
    /// Últimos valores definidos por scripts
    pub overrides: HashMap<String, Value>,
    pub time: f64,
    pub bands: [f32; 64],
    /// Muda quando o usuário altera propriedades
    pub generation: u64,
    /// Animações que algum script controla
    pub anims: HashMap<String, Anim>,
}

/// Estado de uma animação: o quadro no instante `at` e se ela anda.
#[derive(Clone, Copy, Debug)]
pub struct Anim {
    pub at: f64,
    pub frame: f64,
    pub rate: f64,
    pub playing: bool,
}

impl Anim {
    pub fn new(playing: bool) -> Self {
        Self { at: 0.0, frame: 0.0, rate: 1.0, playing }
    }

    pub fn frame(&self, time: f64, fps: f64) -> f64 {
        self.frame + if self.playing { (time - self.at) * fps * self.rate } else { 0.0 }
    }
}

impl Default for Env {
    fn default() -> Self {
        Self { props: Map::new(), overrides: HashMap::new(), time: 0.0, bands: [0.0; 64], generation: 0, anims: HashMap::new() }
    }
}

impl Env {
    /// Agrupa o espectro linear em 64 faixas de largura crescente.
    pub fn set_audio(&mut self, s: &[f32; BINS]) {
        let edge = |i: usize| (1.0 + (BINS as f32 - 2.0) * (i as f32 / 64.0).powf(2.2)) as usize;
        for i in 0..64 {
            let (a, b) = (edge(i), edge(i + 1).max(edge(i) + 1).min(BINS));
            self.bands[i] = s[a..b].iter().copied().fold(0.0, f32::max);
        }
    }

    pub fn bands<const N: usize>(&self) -> [f32; N] {
        let k = 64 / N;
        std::array::from_fn(|i| self.bands[i * k..(i + 1) * k].iter().copied().fold(0.0, f32::max))
    }
}

#[derive(Clone)]
pub struct Code {
    pub source: Rc<str>,
    props: Value,
}

impl Code {
    pub fn properties(&self, env: &Env) -> Value {
        resolve(&self.props, env)
    }
}

#[derive(Clone, Copy)]
struct Key {
    frame: f32,
    value: f32,
    /// Suaviza a chegada e a saída deste ponto
    ease: [bool; 2],
}

struct Curve {
    /// Quadro e valor, por componente
    keys: Vec<Vec<Key>>,
    fps: f32,
    length: f32,
    mode: String,
    relative: bool,
    /// Liga o último ponto de volta ao primeiro, sem salto
    wrap: bool,
    paused: bool,
    name: String,
}

#[derive(Clone)]
pub struct Dyn {
    pub key: String,
    value: Value,
    /// `value` já convertido, para não reler o texto a cada quadro
    parsed: Vec<f32>,
    user: Option<(String, Option<String>)>,
    curve: Option<Rc<Curve>>,
    pub script: Option<Code>,
}

fn user_of(v: &Value) -> Option<(String, Option<String>)> {
    match &v["user"] {
        Value::String(s) => Some((s.clone(), None)),
        o => {
            let cond = &o["condition"];
            let cond = cond.as_str().map(String::from).or((!cond.is_null()).then(|| cond.to_string()));
            Some((o["name"].as_str()?.into(), cond))
        }
    }
}

fn user_value(user: &(String, Option<String>), env: &Env) -> Option<Value> {
    let v = env.props.get(&user.0)?;
    Some(match &user.1 {
        Some(c) => Value::Bool(v.as_str().map_or_else(|| v.to_string(), String::from) == *c),
        None => v.clone(),
    })
}

/// Troca, em profundidade, `{user, value}` pelo valor atual.
pub fn resolve(v: &Value, env: &Env) -> Value {
    match v {
        Value::Object(o) if o.contains_key("value") => {
            user_of(v).and_then(|u| user_value(&u, env)).unwrap_or_else(|| resolve(&o["value"], env))
        }
        Value::Object(o) => o.iter().map(|(k, v)| (k.clone(), resolve(v, env))).collect(),
        _ => v.clone(),
    }
}

impl Dyn {
    pub fn new(key: String, v: &Value, default: Value) -> Self {
        let mut d = Self { key, value: v.clone(), parsed: vec![], user: None, curve: None, script: None };
        if v.is_object() {
            d.value = v["value"].clone();
            d.user = user_of(v);
            d.script = v["script"]
                .as_str()
                .map(|s| Code { source: s.into(), props: v["scriptproperties"].clone() });
            let a = &v["animation"];
            let keys: Vec<Vec<Key>> = (0..4)
                .map_while(|i| a[format!("c{i}")].as_array())
                .map(|k| k.iter().map(|k| Key {
                        frame: num(&k["frame"], 0.0),
                        value: num(&k["value"], 0.0),
                        ease: [k["back"]["enabled"] != false, k["front"]["enabled"] != false],
                    }).collect())
                .collect();
            if keys.iter().any(|k| !k.is_empty()) {
                let o = &a["options"];
                d.curve = Some(Rc::new(Curve {
                    keys,
                    fps: num(&o["fps"], 30.0).max(0.1),
                    length: num(&o["length"], 60.0).max(1.0),
                    mode: o["mode"].as_str().unwrap_or("loop").into(),
                    relative: a["relative"] == true,
                    wrap: o["wraploop"] == true,
                    paused: o["startpaused"] == true,
                    name: o["name"].as_str().unwrap_or("").into(),
                }));
            }
        }
        if d.value.is_null() {
            d.value = default;
        }
        d.parsed = nums(&d.value);
        d
    }

    /// Descrição da animação para os scripts.
    pub fn describe(&self) -> Option<Value> {
        let c = self.curve.as_ref()?;
        Some(serde_json::json!({"key": self.key, "name": c.name, "frames": c.length, "fps": c.fps, "paused": c.paused}))
    }

    /// Se o valor pode mudar de um quadro para outro.
    pub fn dynamic(&self) -> bool {
        self.curve.is_some() || self.script.is_some()
    }

    pub fn raw(&self, env: &Env) -> Value {
        if let Some(v) = env.overrides.get(&self.key) {
            return v.clone();
        }
        if let Some(v) = self.user.as_ref().and_then(|u| user_value(u, env)) {
            return v;
        }
        if let Some(c) = &self.curve {
            let base = nums(&self.value);
            let state = env.anims.get(&self.key).copied().unwrap_or(Anim::new(!c.paused));
            let t = state.frame(env.time, c.fps as f64) as f32;
            let t = match c.mode.as_str() {
                "single" => t.min(c.length),
                "mirror" => {
                    let x = t.rem_euclid(c.length * 2.0);
                    if x > c.length { c.length * 2.0 - x } else { x }
                }
                _ => t.rem_euclid(c.length),
            };
            let v: Vec<Value> = c
                .keys
                .iter()
                .enumerate()
                .map(|(i, k)| {
                    let b = base.get(i).copied().unwrap_or(0.0);
                    let a = sample(k, t, c.wrap.then_some(c.length));
                    (if c.relative { b + a } else { a }).into()
                })
                .collect();
            return Value::Array(v);
        }
        self.value.clone()
    }

    /// Números fixos, quando nada os altera neste quadro.
    fn constant(&self, env: &Env) -> Option<&[f32]> {
        (self.user.is_none() && self.curve.is_none() && !env.overrides.contains_key(&self.key)).then_some(&self.parsed)
    }

    pub fn num(&self, env: &Env) -> f32 {
        if let Some(v) = self.constant(env) {
            return v.first().copied().unwrap_or(0.0);
        }
        num(&self.raw(env), 0.0)
    }

    pub fn nums(&self, env: &Env) -> Vec<f32> {
        self.constant(env).map_or_else(|| nums(&self.raw(env)), <[f32]>::to_vec)
    }

    pub fn vec3(&self, env: &Env) -> [f32; 3] {
        match self.constant(env) {
            Some([a]) => return [*a; 3],
            Some([a, b, c, ..]) => return [*a, *b, *c],
            _ => {}
        }
        vec3(&self.raw(env), [0.0; 3])
    }

    pub fn flag(&self, env: &Env) -> bool {
        match self.raw(env) {
            Value::Bool(b) => b,
            Value::String(s) => !matches!(s.as_str(), "" | "0" | "false"),
            v => num(&v, 0.0) != 0.0,
        }
    }

    pub fn string(&self, env: &Env) -> String {
        match self.raw(env) {
            Value::String(s) => s,
            Value::Null => String::new(),
            v => v.to_string(),
        }
    }
}

fn sample(k: &[Key], t: f32, wrap: Option<f32>) -> f32 {
    let i = k.partition_point(|p| p.frame <= t);
    let shift = |k: Key, by: f32| Key { frame: k.frame + by, ..k };
    let before = i.checked_sub(1).map(|i| k[i]).or_else(|| wrap.and_then(|l| Some(shift(*k.last()?, -l))));
    let after = k.get(i).copied().or_else(|| wrap.and_then(|l| Some(shift(*k.first()?, l))));
    match (before, after) {
        (Some(a), Some(b)) if b.frame > a.frame => {
            let x = (t - a.frame) / (b.frame - a.frame);
            let d = b.value - a.value;
            // Hermite: tangente nula onde há suavização, reta onde não há
            let (m0, m1) = (if a.ease[1] { 0.0 } else { d }, if b.ease[0] { 0.0 } else { d });
            let (x2, x3) = (x * x, x * x * x);
            a.value + d * (3.0 * x2 - 2.0 * x3) + m0 * (x3 - 2.0 * x2 + x) + m1 * (x3 - x2)
        }
        (Some(a), _) => a.value,
        (None, Some(b)) => b.value,
        (None, None) => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn user_conditions_and_curves() {
        let mut env = Env::default();
        env.props.insert("modo".into(), json!("2"));
        let d = Dyn::new("a".into(), &json!({"user": {"name": "modo", "condition": "2"}, "value": false}), json!(true));
        assert!(d.flag(&env));
        env.props.insert("modo".into(), json!("1"));
        assert!(!d.flag(&env));
        let c = json!({"animation": {"c0": [{"frame": 0, "value": 0}, {"frame": 10, "value": 1}],
            "options": {"fps": 10, "length": 10, "mode": "single"}}, "value": 5});
        env.time = 9.0;
        assert_eq!(Dyn::new("b".into(), &c, json!(0)).num(&env), 1.0);
    }

    #[test]
    fn looped_curve_has_no_jump() {
        let c = json!({"animation": {"c0": [{"frame": 0, "value": 0}, {"frame": 30, "value": 60}],
            "options": {"fps": 10, "length": 60, "mode": "loop", "wraploop": true}}, "value": 0});
        let d = Dyn::new("a".into(), &c, json!(0));
        let mut env = Env::default();
        let mut last = d.num(&env);
        for i in 1..=1300 {
            env.time = i as f64 * 0.01;
            let v = d.num(&env);
            assert!((v - last).abs() < 0.6, "salto em {}: {last} -> {v}", env.time);
            last = v;
        }
    }
}
