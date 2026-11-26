//! scholarly-provider: an academic metadata provider for BookOrbit.
//!
//! A small HTTP sidecar that answers BookOrbit's metadata searches from
//! OpenAlex (primary) and Crossref (canonical fallback, ISBN), covering
//! journal articles, books, chapters, theses and conference papers.

pub mod app;
pub mod config;
pub mod covers;
pub mod error;
pub mod http;
pub mod ids;
pub mod limiters;
pub mod mapping;
pub mod model;
pub mod rank;
pub mod sources;
pub mod text;
