//! Os dados do PMail: o que as fontes de `app.contract` respondem. Por enquanto a caixa de entrada é
//! uma amostra fixa; o IMAP entra no spike (issue #1). Guia: docs/reference.md do Exact,
//! "Rust data sources".

use exact_runner::{DataError, DataSource, Value};

#[allow(dead_code, clippy::all, clippy::pedantic)]
mod shapes {
    include!(concat!(env!("OUT_DIR"), "/shapes.rs"));
}
mod amostra;

use shapes::ContractValue;

/// A fonte de dados do app.
#[derive(Default)]
pub struct PMail;

impl DataSource for PMail {
    fn query(&mut self, source: &str, args: &[Value]) -> Result<Value, DataError> {
        match source {
            "inbox" => {
                if !args.is_empty() {
                    return Err(DataError::BadArguments(source.into()));
                }
                Ok(amostra::caixa_de_entrada().to_value())
            }
            _ => Err(DataError::UnknownSource(source.into())),
        }
    }
}
