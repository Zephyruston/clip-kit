//! Monochrome inline SVG icons for the GPUI panel.
//!
//! GPUI rasterizes SVG data into an alpha mask and tints it with the element's
//! text color, so every icon uses plain black paint and inherits `text_color`.

pub const STAR_OUTLINE_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><polygon points="8,3 9.41,6.66 13.33,6.87 10.28,9.34 11.29,13.14 8,11 4.71,13.14 5.72,9.34 2.67,6.87 6.59,6.66" fill="none" stroke="#000000" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"##;

pub const STAR_FILLED_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><polygon points="8,3 9.41,6.66 13.33,6.87 10.28,9.34 11.29,13.14 8,11 4.71,13.14 5.72,9.34 2.67,6.87 6.59,6.66" fill="#000000"/></svg>"##;

pub const CLOSE_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><path d="M4 4l8 8M12 4l-8 8" fill="none" stroke="#000000" stroke-width="1.5" stroke-linecap="round"/></svg>"##;

pub const WARNING_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><path d="M8 2.2 14.6 13.4H1.4Z" fill="none" stroke="#000000" stroke-width="1.5" stroke-linejoin="round"/><path d="M8 6.4v3.2M8 11.5v.2" fill="none" stroke="#000000" stroke-width="1.5" stroke-linecap="round"/></svg>"##;
