use serde::{Deserialize, Serialize};
use sigmaray_core::MapKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Height,
    Normal,
    Occlusion,
    Material,
    Bake,
    Seamless,
    Sky,
    Ai,
    Utility,
    Composite,
}

impl Category {
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Height => "height",
            Category::Normal => "normal",
            Category::Occlusion => "occlusion",
            Category::Material => "material",
            Category::Bake => "bake",
            Category::Seamless => "seamless",
            Category::Sky => "sky",
            Category::Ai => "ai",
            Category::Utility => "utility",
            Category::Composite => "composite",
        }
    }
}

impl std::str::FromStr for Category {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        serde_json::from_value(serde_json::Value::String(s.to_string())).map_err(|_| format!("unknown category '{s}'"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortType {
    Image,
    Mesh,
    Scalar,
    Text,
    Json,
}

/// A typed input or output of a generator.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PortSpec {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: PortType,
    /// For image ports: the semantic map kind consumed or produced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<MapKind>,
    /// For image ports: required channel count (if any).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u8>,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

impl PortSpec {
    pub fn new(name: impl Into<String>, ty: PortType) -> Self {
        Self { name: name.into(), ty, kind: None, channels: None, required: false, description: String::new() }
    }
    pub fn image(name: impl Into<String>) -> Self {
        Self::new(name, PortType::Image)
    }
    pub fn mesh(name: impl Into<String>) -> Self {
        Self::new(name, PortType::Mesh)
    }
    pub fn scalar(name: impl Into<String>) -> Self {
        Self::new(name, PortType::Scalar)
    }
    pub fn json(name: impl Into<String>) -> Self {
        Self::new(name, PortType::Json)
    }
    pub fn kind(mut self, kind: MapKind) -> Self {
        self.kind = Some(kind);
        self
    }
    pub fn channels(mut self, c: u8) -> Self {
        self.channels = Some(c);
        self
    }
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }
    pub fn doc(mut self, d: impl Into<String>) -> Self {
        self.description = d.into();
        self
    }

    /// Whether an output port can feed this input port.
    pub fn accepts(&self, output: &PortSpec) -> bool {
        self.ty == output.ty
    }
}

/// Resources a generator needs. Plugins must have each capability approved by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    Gpu,
    AiLocal,
    Network,
    Filesystem,
}

impl std::str::FromStr for Capability {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "gpu" => Ok(Self::Gpu),
            "ai-local" => Ok(Self::AiLocal),
            "network" => Ok(Self::Network),
            "filesystem" => Ok(Self::Filesystem),
            _ => Err(format!("unknown capability '{s}'")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum Source {
    #[default]
    Builtin,
    Plugin(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Example {
    pub description: String,
    /// Equivalent CLI invocation.
    pub cli: String,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub params: serde_json::Value,
}

/// Static description of a generator: identity, ports, capabilities and docs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeneratorDescriptor {
    /// Dotted identifier, e.g. `normal.from_height`.
    pub id: String,
    pub version: u32,
    pub name: String,
    pub category: Category,
    #[serde(default)]
    pub description: String,
    /// Short CLI verbs that resolve to this generator (e.g. `normal`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    pub inputs: Vec<PortSpec>,
    pub outputs: Vec<PortSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<Capability>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<Example>,
    /// Whether outputs are bit-identical for identical inputs and params.
    #[serde(default = "yes")]
    pub deterministic: bool,
    /// Whether outputs tile seamlessly when the image inputs do.
    #[serde(default)]
    pub preserves_tiling: bool,
    #[serde(default)]
    pub source: Source,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
}

fn yes() -> bool {
    true
}

impl GeneratorDescriptor {
    pub fn new(id: impl Into<String>, version: u32, name: impl Into<String>, category: Category) -> Self {
        Self {
            id: id.into(),
            version,
            name: name.into(),
            category,
            description: String::new(),
            aliases: vec![],
            inputs: vec![],
            outputs: vec![],
            capabilities: vec![],
            tags: vec![],
            examples: vec![],
            deterministic: true,
            preserves_tiling: false,
            source: Source::Builtin,
            license: None,
        }
    }

    pub fn description(mut self, d: impl Into<String>) -> Self {
        self.description = d.into();
        self
    }
    pub fn alias(mut self, a: impl Into<String>) -> Self {
        self.aliases.push(a.into());
        self
    }
    pub fn input(mut self, p: PortSpec) -> Self {
        self.inputs.push(p);
        self
    }
    pub fn output(mut self, p: PortSpec) -> Self {
        self.outputs.push(p);
        self
    }
    pub fn capability(mut self, c: Capability) -> Self {
        if !self.capabilities.contains(&c) {
            self.capabilities.push(c);
        }
        self
    }
    pub fn tag(mut self, t: impl Into<String>) -> Self {
        self.tags.push(t.into());
        self
    }
    pub fn example(mut self, description: impl Into<String>, cli: impl Into<String>) -> Self {
        self.examples.push(Example { description: description.into(), cli: cli.into(), params: serde_json::Value::Null });
        self
    }
    pub fn tiling(mut self) -> Self {
        self.preserves_tiling = true;
        self
    }
    pub fn nondeterministic(mut self) -> Self {
        self.deterministic = false;
        self
    }
    pub fn license(mut self, l: impl Into<String>) -> Self {
        self.license = Some(l.into());
        self
    }

    /// `id@version`, the form pinned by recipes.
    pub fn versioned_id(&self) -> String {
        format!("{}@{}", self.id, self.version)
    }

    pub fn input_port(&self, name: &str) -> Option<&PortSpec> {
        self.inputs.iter().find(|p| p.name == name)
    }

    pub fn output_port(&self, name: &str) -> Option<&PortSpec> {
        self.outputs.iter().find(|p| p.name == name)
    }

    /// Check identifier syntax and port sanity. Used by the registry and the conformance suite.
    pub fn validate(&self) -> Result<(), String> {
        let valid_seg = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        let segs: Vec<&str> = self.id.split('.').collect();
        if segs.len() < 2 || !segs.iter().all(|s| valid_seg(s)) {
            return Err(format!("generator id '{}' must look like 'group.name' (lowercase, digits, '_')", self.id));
        }
        if self.version == 0 {
            return Err(format!("{}: version must be >= 1", self.id));
        }
        if self.outputs.is_empty() {
            return Err(format!("{}: at least one output port is required", self.id));
        }
        for (dir, ports) in [("input", &self.inputs), ("output", &self.outputs)] {
            let mut seen = std::collections::HashSet::new();
            for p in ports {
                if !valid_seg(&p.name) {
                    return Err(format!("{}: invalid {dir} port name '{}'", self.id, p.name));
                }
                if !seen.insert(p.name.as_str()) {
                    return Err(format!("{}: duplicate {dir} port '{}'", self.id, p.name));
                }
            }
        }
        Ok(())
    }
}
