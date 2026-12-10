//! `#[generator]` registers a generator type with the Sigmaray registry at link time.
//!
//! * `#[generator]` on a type implementing `TypedGenerator + Default` (the common case).
//! * `#[generator(raw)]` on a type implementing `Generator + Default` directly.

use proc_macro::TokenStream;
use quote::quote;
use syn::{DeriveInput, Ident, parse_macro_input};

#[proc_macro_attribute]
pub fn generator(attr: TokenStream, item: TokenStream) -> TokenStream {
    let raw = if attr.is_empty() {
        false
    } else {
        let flag = parse_macro_input!(attr as Ident);
        if flag != "raw" {
            return syn::Error::new(flag.span(), "expected `raw` or no arguments").to_compile_error().into();
        }
        true
    };
    let input = parse_macro_input!(item as DeriveInput);
    let name = &input.ident;
    let factory = if raw {
        quote! { ::std::sync::Arc::new(<#name as ::std::default::Default>::default()) }
    } else {
        quote! { ::std::sync::Arc::new(::sigmaray_sdk::Typed::new(<#name as ::std::default::Default>::default())) }
    };
    quote! {
        #input
        ::sigmaray_sdk::inventory::submit! {
            ::sigmaray_sdk::GeneratorRegistration {
                factory: || -> ::std::sync::Arc<dyn ::sigmaray_sdk::Generator> { #factory },
            }
        }
    }
    .into()
}
