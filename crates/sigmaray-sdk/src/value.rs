use std::collections::BTreeMap;
use std::sync::Arc;

use sigmaray_core::{Error, Image, Mesh, Result};

use crate::PortType;

/// A value flowing through a port.
#[derive(Debug, Clone)]
pub enum Value {
    Image(Arc<Image>),
    Mesh(Arc<Mesh>),
    Scalar(f64),
    Text(String),
    Json(serde_json::Value),
}

impl Value {
    pub fn port_type(&self) -> PortType {
        match self {
            Value::Image(_) => PortType::Image,
            Value::Mesh(_) => PortType::Mesh,
            Value::Scalar(_) => PortType::Scalar,
            Value::Text(_) => PortType::Text,
            Value::Json(_) => PortType::Json,
        }
    }

    pub fn content_hash(&self) -> String {
        match self {
            Value::Image(i) => i.content_hash(),
            Value::Mesh(m) => m.content_hash(),
            Value::Scalar(s) => format!("s:{s}"),
            Value::Text(t) => format!("t:{t}"),
            Value::Json(j) => format!("j:{j}"),
        }
    }
}

impl From<Image> for Value {
    fn from(i: Image) -> Self {
        Value::Image(Arc::new(i))
    }
}
impl From<Arc<Image>> for Value {
    fn from(i: Arc<Image>) -> Self {
        Value::Image(i)
    }
}
impl From<Mesh> for Value {
    fn from(m: Mesh) -> Self {
        Value::Mesh(Arc::new(m))
    }
}
impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Value::Scalar(v)
    }
}
impl From<serde_json::Value> for Value {
    fn from(v: serde_json::Value) -> Self {
        Value::Json(v)
    }
}

/// Named port values: the inputs or outputs of one generator run.
#[derive(Debug, Clone, Default)]
pub struct Ports(pub BTreeMap<String, Value>);

impl Ports {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn single(name: impl Into<String>, v: impl Into<Value>) -> Self {
        let mut p = Self::new();
        p.insert(name, v);
        p
    }

    pub fn with(mut self, name: impl Into<String>, v: impl Into<Value>) -> Self {
        self.insert(name, v);
        self
    }

    pub fn insert(&mut self, name: impl Into<String>, v: impl Into<Value>) {
        self.0.insert(name.into(), v.into());
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    pub fn remove(&mut self, name: &str) -> Option<Value> {
        self.0.remove(name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.0.iter()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn image(&self, name: &str) -> Result<&Arc<Image>> {
        match self.0.get(name) {
            Some(Value::Image(i)) => Ok(i),
            Some(other) => Err(Error::input(format!("port '{name}' expects an image, got {:?}", other.port_type()))),
            None => Err(Error::input(format!("missing required image input '{name}'"))),
        }
    }

    pub fn opt_image(&self, name: &str) -> Option<&Arc<Image>> {
        match self.0.get(name) {
            Some(Value::Image(i)) => Some(i),
            _ => None,
        }
    }

    pub fn mesh(&self, name: &str) -> Result<&Arc<Mesh>> {
        match self.0.get(name) {
            Some(Value::Mesh(m)) => Ok(m),
            Some(other) => Err(Error::input(format!("port '{name}' expects a mesh, got {:?}", other.port_type()))),
            None => Err(Error::input(format!("missing required mesh input '{name}'"))),
        }
    }

    pub fn opt_mesh(&self, name: &str) -> Option<&Arc<Mesh>> {
        match self.0.get(name) {
            Some(Value::Mesh(m)) => Some(m),
            _ => None,
        }
    }

    pub fn scalar(&self, name: &str) -> Option<f64> {
        match self.0.get(name) {
            Some(Value::Scalar(s)) => Some(*s),
            _ => None,
        }
    }

    pub fn into_inner(self) -> BTreeMap<String, Value> {
        self.0
    }
}

impl IntoIterator for Ports {
    type Item = (String, Value);
    type IntoIter = std::collections::btree_map::IntoIter<String, Value>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl FromIterator<(String, Value)> for Ports {
    fn from_iter<T: IntoIterator<Item = (String, Value)>>(iter: T) -> Self {
        Ports(iter.into_iter().collect())
    }
}
