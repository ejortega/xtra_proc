extern crate proc_macro;

use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::parse::{Parse, ParseStream, Result};
use syn::*;

// Parse either a struct or an impl block after #[actor]
enum Item {
    Struct(ItemStruct),
    Impl(ItemImpl),
}

impl Parse for Item {
    fn parse(input: ParseStream) -> Result<Self> {
        let lookahead = input.lookahead1();

        Ok(if lookahead.peek(Token![impl]) {
            Item::Impl(input.parse()?)
        } else {
            Item::Struct(input.parse()?)
        })
    }
}

#[proc_macro_attribute]
pub fn actor(_args: TokenStream, input: TokenStream) -> TokenStream {
    let input = syn::parse_macro_input!(input as Item);
    TokenStream::from(match input {
        Item::Struct(x) => actor_struct(x),
        Item::Impl(x) => actor_impl(x),
    })
}

#[proc_macro_attribute]
pub fn handler(_: TokenStream, input: TokenStream) -> TokenStream {
    input
}

fn actor_struct(item_struct: ItemStruct) -> proc_macro2::TokenStream {
    let ItemStruct {
        attrs,
        ident,
        generics,
        fields,
        semi_token,
        ..
    } = item_struct;

    let actor_mod = format_ident!("__Actor{}", ident);

    quote! {
        #[doc(hidden)]
        #[allow(non_snake_case)]
        mod #actor_mod {
            use super::*;
            #(#attrs)*
            pub struct #ident #generics #fields #semi_token

            impl ::xtra::Actor for #ident {
                type Stop = ();

                fn stopped(self) -> ::std::pin::Pin<
                    Box<dyn ::std::future::Future<Output = Self::Stop> + Send>
                > {
                    Box::pin(async {})
                }
            }
        }
    }
}

fn actor_impl(item_impl: ItemImpl) -> proc_macro2::TokenStream {
    let name = get_name(&item_impl);
    let mod_name = format_ident!("__Actor{}", name);

    let non_handler_methods = item_impl
        .items
        .iter()
        .filter(|x: &&syn::ImplItem| handler_function(x))
        .cloned()
        .collect::<Vec<_>>();

    let handler_methods = item_impl
        .items
        .iter()
        .filter(|x| !handler_function(x))
        .cloned()
        .collect::<Vec<_>>();

    let method_new = non_handler_methods
        .iter()
        .find_map(|it| match it {
            ImplItem::Fn(f) if f.sig.ident == "new" => Some(f),
            _ => None,
        })
        .expect("Actor must have a `new` method");

    let args = method_new
        .sig
        .inputs
        .iter()
        .filter_map(|arg| match arg {
            FnArg::Typed(t) => Some(t.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();

    let arglist_clone = args.iter().map(|t| t.pat.clone());
    let message_structs = generate_message_structs(&name, &handler_methods);
    let handlers = generate_handlers(&name, &handler_methods);
    let api_methods = generate_api_methods(&name, &handler_methods);

    // Instead of a Spawner generic, provide a simple start function using spawn_tokio
    let starter = quote! {
        pub fn start_tokio(#(#args),*) -> Self {
            let addr = ::xtra::spawn_tokio(
                #mod_name::#name::new(#(#arglist_clone),*),
                ::xtra::Mailbox::unbounded()
            );
            Self { addr }
        }
    };

    quote! {
        impl #mod_name::#name {
            #(#non_handler_methods)*
            #(#handler_methods)*
        }

        #[derive(Clone)]
        pub struct #name {
            addr: ::xtra::Address<#mod_name::#name>,
        }

        #message_structs
        #handlers

        impl #name {
            #starter
            #(#api_methods)*
        }
    }
}

fn generate_api_methods(actor_name: &Ident, items: &[ImplItem]) -> Vec<proc_macro2::TokenStream> {
    items
        .iter()
        .map(|x| generate_api_method(actor_name, x))
        .collect()
}

fn generate_api_method(actor_name: &Ident, item: &ImplItem) -> proc_macro2::TokenStream {
    let item = match item {
        ImplItem::Fn(x) => x,
        _ => panic!("tried to generate API for non-fn handler"),
    };

    let fn_name = item.sig.ident.clone();
    let msg_name = format_ident!("__{}__{}", actor_name, fn_name);

    let args_typed = item
        .sig
        .inputs
        .iter()
        .filter_map(|x| match x {
            FnArg::Typed(t) => Some(t.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();

    let ret_type = &item.sig.output;

    let arg_pats = args_typed.iter().map(|t| t.pat.clone());

    quote! {
        pub async fn #fn_name(&self, #(#args_typed),*) #ret_type {
            self.addr
                .send(#msg_name { #(#arg_pats),* })
                .await
                .expect("Actor has died")
        }
    }
}

fn generate_message_structs(actor_name: &Ident, items: &[ImplItem]) -> proc_macro2::TokenStream {
    let msg_structs = items.iter().map(|x| generate_msg_struct(actor_name, x));
    quote! { #(#msg_structs)* }
}

fn generate_msg_struct(actor_name: &Ident, item: &ImplItem) -> proc_macro2::TokenStream {
    let item = match item {
        ImplItem::Fn(x) => x,
        _ => panic!("tried to generate struct for non fn handler"),
    };

    let fn_name = item.sig.ident.clone();
    let msg_name = format_ident!("__{}__{}", actor_name, fn_name);

    let args_typed = item
        .sig
        .inputs
        .iter()
        .filter_map(|x| match x {
            FnArg::Typed(t) => Some(t.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();

    quote! {
        #[doc(hidden)]
        #[allow(non_camel_case_types)]
        struct #msg_name {
            #(#args_typed),*
        }
    }
}

fn generate_handlers(actor_name: &Ident, items: &[ImplItem]) -> proc_macro2::TokenStream {
    let handlers = items.iter().map(|x| generate_handler(actor_name, x));
    quote! { #(#handlers)* }
}

fn generate_handler(actor_name: &Ident, item: &ImplItem) -> proc_macro2::TokenStream {
    let item = match item {
        ImplItem::Fn(x) => x,
        _ => panic!("tried to generate struct for non fn handler"),
    };

    let fn_name = item.sig.ident.clone();
    let msg_name = format_ident!("__{}__{}", actor_name, fn_name);
    let mod_name = format_ident!("__Actor{}", actor_name);

    let args_typed = item
        .sig
        .inputs
        .iter()
        .filter_map(|x| match x {
            FnArg::Typed(t) => Some(t.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();

    let arg_names_from_struct = args_typed.iter().map(|t| {
        let pat = &t.pat;
        quote! { args.#pat }
    });

    let return_ty = match &item.sig.output {
        ReturnType::Default => parse_quote! { () },
        ReturnType::Type(_, ty) => (*ty).clone(),
    };

    quote! {
        impl ::xtra::Handler<#msg_name> for #mod_name::#actor_name {
            type Return = #return_ty;

            fn handle<'a>(
                &'a mut self,
                args: #msg_name,
                _ctx: &mut ::xtra::Context<Self>
            ) -> ::core::pin::Pin<
                Box<dyn ::core::future::Future<Output = Self::Return> + Send + 'a>
            > {
                Box::pin(async move {
                    self.#fn_name(#(#arg_names_from_struct),*).await
                })
            }
        }
    }
}

fn get_name(block: &ItemImpl) -> proc_macro2::Ident {
    let self_ty_path = match &*block.self_ty {
        Type::Path(path) => &path.path,
        _ => panic!("unsupported self type in #[actor] impl"),
    };
    self_ty_path.segments.last().unwrap().ident.clone()
}

fn handler_function(x: &ImplItem) -> bool {
    if let ImplItem::Fn(f) = x {
        let has_handler_attr = f.attrs.iter().any(|a| {
            a.path()
                .segments
                .last()
                .map(|s| s.ident == "handler")
                .unwrap_or(false)
        });
        !has_handler_attr
    } else {
        true
    }
}
