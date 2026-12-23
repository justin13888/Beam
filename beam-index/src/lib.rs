pub(crate) mod disc;
/// Entry points for the `fuzz/` targets into the disc parsers, which have no
/// public path (#522). Compiled only under `cfg(fuzzing)`, which `cargo fuzz`
/// sets.
#[cfg(fuzzing)]
#[doc(hidden)]
pub mod fuzzing {
    pub use crate::disc::{Playlist, blu_ray_playlist, dvd_title_set_duration};
}
pub mod library_file;
pub mod probe;
pub mod providers;
pub mod repositories;
pub mod runtime;
pub mod services;
#[cfg(test)]
pub(crate) mod test_metrics;
