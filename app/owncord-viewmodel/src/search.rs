//! Search: what was found and what the query suggests.

pub(crate) mod results;
pub mod suggest;

pub use results::{
    FilterChip, HitGroup, MIN_QUERY_CHARS, Preview, SearchResults, SearchStatus, SearchTicket,
    StandIns, breaks_line, filter_chips, hit_preview, hit_time, is_searchable, one_plain_line,
    plain_line, plain_lines, remove_filter,
};
