//! Keep Rust's format checking (including named captures) in every locale.
//! Only the selected branch evaluates the caller's formatting arguments.
use proc_macro::TokenStream;
use quote::quote;
use std::{collections::BTreeMap, sync::LazyLock};
use syn::LitStr;

// One line per message, in Language discriminant order:
// zh-CN (source key) | en | zh-TW | ja | fr | de | es | ar.
// Preserve whitespace, Rust placeholders, literal \n and \t sequences.
type Row = [String; 8];

static MESSAGES: LazyLock<BTreeMap<String, Row>> = LazyLock::new(|| {
    let mut messages = BTreeMap::new();
    for file in [
        include_str!("../../locales/app.txt"),
        include_str!("../../locales/menus.txt"),
        include_str!("../../locales/settings.txt"),
        include_str!("../../locales/setup.txt"),
        include_str!("../../locales/control.txt"),
        include_str!("../../locales/system.txt"),
        include_str!("../../locales/tools.txt"),
        include_str!("../../locales/catalog.txt"),
    ] {
        for line in file.lines().filter(|s| !s.is_empty()) {
            let row: Row = line
                .split('|')
                .map(|s| s.replace("\\n", "\n").replace("\\t", "\t"))
                .collect::<Vec<_>>()
                .try_into()
                .unwrap_or_else(|_| panic!("Expected 8 languages in {line}"));
            assert!(
                row.iter().all(|s| !s.is_empty() && !s.contains('\0')),
                "{line}"
            );
            let key = row[0].clone();
            assert!(
                messages.insert(key.clone(), row).is_none(),
                "Duplicate translation for {key}"
            );
        }
    }
    messages
});

#[proc_macro]
pub fn catalog(_: TokenStream) -> TokenStream {
    let rows = MESSAGES.values().map(|row| quote! { [#(#row),*] });
    quote! { &[#(#rows),*] }.into()
}

#[proc_macro]
pub fn tf(input: TokenStream) -> TokenStream {
    let mut args = input.into_iter();
    let literal = args.next().expect("missing format string");
    let key = syn::parse::<LitStr>(TokenStream::from(literal)).expect("expected a format string");
    let Some(row) = MESSAGES.get(&key.value()) else {
        return syn::Error::new(key.span(), "Missing translation")
            .to_compile_error()
            .into();
    };
    let rest = proc_macro2::TokenStream::from(args.collect::<TokenStream>());
    let branches = row.iter().enumerate().map(|(i, s)| {
        let text = LitStr::new(s, key.span());
        quote! { #i => ::std::format!(#text #rest), }
    });
    quote! {
        match ::sirius_i18n::current() as usize {
            #(#branches)*
            _ => unreachable!(),
        }
    }
    .into()
}
