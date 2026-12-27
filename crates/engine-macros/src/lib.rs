//! The `#[query]` attribute of `paxsite-engine`.

use proc_macro::TokenStream;
use proc_macro2::{Ident, TokenStream as Tokens};
use quote::{format_ident, quote};
use syn::{
    Error, Expr, ExprLit, FnArg, ItemFn, Lit, Meta, Pat, ReturnType, Type, parse_macro_input,
    spanned::Spanned as _,
};

/// Makes a query of an async function.
///
/// ```ignore
/// /// The number of words in a file.
/// #[query]
/// pub async fn words(cx: &Cx, path: PathBuf) -> usize { … }
/// ```
///
/// gives a type `Words(pub PathBuf)` that implements `Query`, and a function `words` that makes
/// one from anything that converts into the arguments. So `words("a.txt")` is a question, and
/// `cx.get(words("a.txt")).await` is its answer. The first argument has to be the `Cx`. The others
/// are what tells one node of the query from another.
#[proc_macro_attribute]
pub fn query(options: TokenStream, function: TokenStream) -> TokenStream {
    if !options.is_empty() {
        let error = Error::new(Tokens::from(options).span(), "`#[query]` takes no options");
        return error.to_compile_error().into();
    }
    let function = parse_macro_input!(function as ItemFn);
    expand(function)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

// --- Private implementation details ---

struct Argument {
    name: Ident,
    ty: Type,
    is_mutable: bool,
}

fn expand(function: ItemFn) -> syn::Result<Tokens> {
    let ItemFn {
        attrs,
        vis,
        sig,
        block,
    } = function;
    if sig.asyncness.is_none() {
        return Err(Error::new(sig.span(), "a query is an async function"));
    }
    if !sig.generics.params.is_empty() {
        return Err(Error::new(sig.generics.span(), "a query can't be generic"));
    }
    let mut inputs = sig.inputs.iter();
    let cx = match inputs.next() {
        Some(input) => argument(input)?,
        None => {
            return Err(Error::new(
                sig.span(),
                "a query's first argument is the `&Cx`",
            ));
        }
    };
    let arguments = inputs.map(argument).collect::<syn::Result<Vec<_>>>()?;
    let Argument {
        name: cx,
        ty: cx_type,
        ..
    } = cx;
    let output = match &sig.output {
        ReturnType::Default => quote!(()),
        ReturnType::Type(_, ty) => quote!(#ty),
    };

    let is_doc = |attribute: &&syn::Attribute| attribute.path().is_ident("doc");
    let docs: Vec<_> = attrs.iter().filter(is_doc).collect();
    let others: Vec<_> = attrs.iter().filter(|other| !is_doc(other)).collect();
    if docs.is_empty() {
        let message = "a query needs a doc comment, which describes it in the graph";
        return Err(Error::new(sig.ident.span(), message));
    }
    let description = first_sentence(&docs);

    let function = &sig.ident;
    let name = function.to_string().replace('_', " ");
    let question = format_ident!("{}", pascal_case(&function.to_string()));
    let names: Vec<_> = arguments.iter().map(|argument| &argument.name).collect();
    let types: Vec<_> = arguments.iter().map(|argument| &argument.ty).collect();
    let patterns = arguments.iter().map(
        |Argument {
             name, is_mutable, ..
         }| match is_mutable {
            true => quote!(mut #name),
            false => quote!(#name),
        },
    );
    let (definition, construction, pattern) = match arguments.is_empty() {
        true => (quote!(;), quote!(#question), quote!(Self)),
        false => (
            quote!((#(pub #types),*);),
            quote!(#question(#(#names.into()),*)),
            quote!(Self(#(#patterns),*)),
        ),
    };
    let fields = (0..arguments.len()).map(syn::Index::from);

    Ok(quote! {
        #(#docs)*
        #[derive(Clone, PartialEq, Eq, Hash, Debug)]
        #vis struct #question #definition

        #(#docs)*
        #[allow(dead_code)]
        #vis fn #function(#(#names: impl ::core::convert::Into<#types>),*) -> #question {
            #construction
        }

        impl ::paxsite_engine::Query for #question {
            type Output = #output;
            const ABOUT: ::paxsite_engine::About = ::paxsite_engine::About {
                name: #name,
                module: ::core::module_path!(),
                description: #description,
            };

            fn arguments(&self) -> ::std::vec::Vec<::std::string::String> {
                ::std::vec![#(::std::format!("{:?}", self.#fields)),*]
            }

            #(#others)*
            async fn run(self, #cx: #cx_type) -> Self::Output {
                let #pattern = self;
                #block
            }
        }
    })
}

fn argument(input: &FnArg) -> syn::Result<Argument> {
    let FnArg::Typed(input) = input else {
        return Err(Error::new(input.span(), "a query has no `self`"));
    };
    match &*input.pat {
        Pat::Ident(pattern) if pattern.subpat.is_none() && pattern.by_ref.is_none() => {
            Ok(Argument {
                name: pattern.ident.clone(),
                ty: (*input.ty).clone(),
                is_mutable: pattern.mutability.is_some(),
            })
        }
        pattern => Err(Error::new(
            pattern.span(),
            "an argument of a query is a name",
        )),
    }
}

fn pascal_case(name: &str) -> String {
    let words = name.split('_').map(|word| {
        let mut letters = word.chars();
        let first = letters.next().map(|first| first.to_ascii_uppercase());
        first.into_iter().chain(letters).collect::<String>()
    });
    words.collect()
}

/// The first sentence of a doc comment, on one line and without its last full stop.
fn first_sentence(docs: &[&syn::Attribute]) -> String {
    let lines = docs.iter().filter_map(|doc| match &doc.meta {
        Meta::NameValue(doc) => match &doc.value {
            Expr::Lit(ExprLit {
                lit: Lit::Str(line),
                ..
            }) => Some(line.value()),
            _ => None,
        },
        _ => None,
    });
    let first_paragraph: Vec<_> = lines
        .map(|line| line.trim().to_string())
        .take_while(|line| !line.is_empty())
        .collect();
    let paragraph = first_paragraph.join(" ");
    let sentence = paragraph.split(". ").next().unwrap_or_default();
    sentence.trim_end_matches('.').replace(['`', '[', ']'], "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn description(function: &str) -> String {
        let function: ItemFn = syn::parse_str(function).unwrap();
        first_sentence(&function.attrs.iter().collect::<Vec<_>>())
    }

    #[test]
    fn a_description_is_the_first_sentence() {
        let function = "/// The posts of a [`Section`],\n/// newest first. Without drafts.\n///\n\
                        /// More.\nfn f() {}";
        assert_eq!(
            description(function),
            "The posts of a Section, newest first"
        );
        assert_eq!(description("/// One.\nfn f() {}"), "One");
    }

    #[test]
    fn mistakes_are_explained() {
        for (function, error) in [
            ("/// A.\nfn f(cx: &Cx) {}", "async"),
            ("/// A.\nasync fn f() {}", "first argument"),
            ("async fn f(cx: &Cx) {}", "doc comment"),
            ("/// A.\nasync fn f<T>(cx: &Cx, t: T) {}", "generic"),
            ("/// A.\nasync fn f(cx: &Cx, (a, b): (u8, u8)) {}", "a name"),
        ] {
            let message = expand(syn::parse_str(function).unwrap()).unwrap_err();
            assert!(message.to_string().contains(error), "{message}");
        }
    }
}
