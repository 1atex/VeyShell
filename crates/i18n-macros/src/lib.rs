//! Resolve catalog entries at compile time. Never translate arbitrary runtime strings,
//! including terminal output, paths, server names and secrets.
use proc_macro2::{Group, Literal, TokenStream, TokenTree};
use quote::quote;
use std::{collections::HashMap, sync::LazyLock};

static EN: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../en.json")).expect("invalid English catalog")
});

fn translate(tokens: TokenStream) -> TokenStream {
    tokens
        .into_iter()
        .map(|token| match token {
            TokenTree::Group(g) => {
                let mut out = Group::new(g.delimiter(), translate(g.stream()));
                out.set_span(g.span());
                TokenTree::Group(out)
            }
            TokenTree::Literal(lit)
                if lit
                    .to_string()
                    .contains(|ch: char| ('\u{400}'..='\u{4ff}').contains(&ch)) =>
            {
                let Ok(key) = syn::parse_str::<syn::LitStr>(&lit.to_string()) else {
                    return TokenTree::Literal(lit);
                };
                let key = key.value();
                let text = EN
                    .get(&key)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| panic!("missing English translation for {key:?}"));
                let mut out = Literal::string(text);
                out.set_span(lit.span());
                TokenTree::Literal(out)
            }
            other => other,
        })
        .collect()
}

/// Apply to a UI literal or its formatting macro. Rust checks both format strings.
#[proc_macro]
pub fn tr(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let ru = TokenStream::from(input);
    let en = translate(ru.clone());
    quote!(if ::veyra_i18n::english(){#en}else{#ru}).into()
}
/// For static menu and preset tables, keep both arms in read-only memory.
#[proc_macro]
pub fn pair(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let ru = TokenStream::from(input);
    let en = translate(ru.clone());
    quote!(::veyra_i18n::Pair{ru:#ru,en:#en}).into()
}
