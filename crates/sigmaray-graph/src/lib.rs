//! Recipes: declarative, non-destructive node graphs shared by the CLI, agents and the GUI.

mod cache;
mod event;
mod executor;
mod output;
mod recipe;

pub use cache::Cache;
pub use event::{Event, EventSink};
pub use executor::{Executor, NodeReport, Plan, RunOptions, RunResult};
pub use output::{Overwrite, WrittenFile, output_path, write_image_output};
pub use recipe::{InputSpec, Node, OutputSpec, Recipe, Settings, SourceRef};
