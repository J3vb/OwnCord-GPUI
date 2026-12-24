//! Search: what was found and what the query suggests.

pub(crate) mod results;
pub mod suggest;

pub use results::{
    FilterChip, HitGroup, Preview, SearchResults, SearchStatus, SearchTicket, breaks_line,
    filter_chips, hit_preview, hit_time, is_searchable, plain_line, plain_lines, remove_filter,
};
