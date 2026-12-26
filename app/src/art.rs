use veyra_ui::{Canvas, rect};

pub fn logo(c: &Canvas, accent: u32, tertiary: u32) {
    let area = rect(16., 7., 46., 46.);
    c.symbol("veyra-left", area, 46., accent);
    c.symbol("veyra-wing", area, 46., tertiary);
    c.symbol("veyra-prompt", area, 46., accent);
}
