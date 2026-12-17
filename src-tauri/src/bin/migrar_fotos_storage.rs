#![allow(dead_code)]

//! Migra para o Supabase Storage as fotos antigas gravadas como data URI em
//! `equipamento_imagens.storage_path`. Só roda quando alguém manda: não é chamado no startup,
//! em migration nem no `production_migrate`.
//!
//! Uso (ver docs/FOTOS_STORAGE.md):
//!   DATABASE_URL=… cargo run --manifest-path src-tauri/Cargo.toml --bin migrar_fotos_storage
//!       → simulação: lista o que faria, não envia nem altera nada.
//!   DATABASE_URL=… cargo run --manifest-path src-tauri/Cargo.toml --bin migrar_fotos_storage -- --executar
//!       → sobe cada foto, baixa de volta, compara o SHA-256 e só então troca a linha.
//!
//! Opções: `--limite N` (padrão 1000). `AUTOOS_SUPABASE_URL` substitui o projeto deduzido do
//! usuário Supavisor (`postgres.<ref>`). Repetir é seguro: só pega o que ainda é data URI.

#[path = "../commands/mod.rs"]
mod commands;
#[path = "../db.rs"]
mod db;

use anyhow::{bail, Context, Result};
use commands::fotos_storage::{migrar_fotos_data_uri, ClienteFotos};
use sqlx::postgres::PgPoolOptions;
use std::io::Write;
use std::time::Duration;

struct Opcoes {
    executar: bool,
    limite: i64,
}

fn ler_opcoes(args: &[String]) -> Result<Opcoes> {
    let mut opcoes = Opcoes {
        executar: false,
        limite: 1000,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--executar" => opcoes.executar = true,
            "--limite" => {
                let valor = iter.next().context("--limite precisa de um número")?;
                opcoes.limite = valor.parse().context("--limite precisa de um número")?;
                if opcoes.limite <= 0 {
                    bail!("--limite precisa ser positivo");
                }
            }
            outro => bail!(
                "opção desconhecida: {outro}. Uso: migrar_fotos_storage [--executar] [--limite N]"
            ),
        }
    }
    Ok(opcoes)
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opcoes = ler_opcoes(&args)?;

    let database_url = std::env::var("DATABASE_URL").context("defina DATABASE_URL")?;
    let url_projeto = std::env::var("AUTOOS_SUPABASE_URL")
        .ok()
        .filter(|valor| !valor.trim().is_empty())
        .or_else(|| db::url_projeto_supabase_da_conexao(&database_url))
        .context("não deu para deduzir o projeto Supabase; defina AUTOOS_SUPABASE_URL")?;
    let cliente = ClienteFotos::para_projeto(&url_projeto).map_err(anyhow::Error::msg)?;

    let pool = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(15))
        .connect(&database_url)
        .await
        .context("não foi possível conectar ao banco")?;

    let tem_funcao: bool = sqlx::query_scalar(
        "SELECT to_regprocedure('public.autoos_fotos_emitir_tiquete(text,integer,integer,text,text[])') IS NOT NULL",
    )
    .fetch_one(&pool)
    .await?;
    if !tem_funcao {
        bail!("a migration 0075 ainda não foi aplicada neste banco");
    }

    writeln!(
        std::io::stderr(),
        "Projeto: {url_projeto} · modo: {}",
        if opcoes.executar {
            "EXECUÇÃO"
        } else {
            "simulação (use --executar para valer)"
        }
    )?;
    let relatorio = migrar_fotos_data_uri(&pool, &cliente, opcoes.executar, opcoes.limite)
        .await
        .map_err(anyhow::Error::msg)?;
    writeln!(
        std::io::stdout(),
        "{}",
        serde_json::to_string_pretty(&relatorio)?
    )?;
    if !relatorio.erros.is_empty() {
        bail!(
            "{} foto(s) com erro; nenhuma delas foi alterada no banco",
            relatorio.erros.len()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulacao_e_o_padrao() {
        let opcoes = ler_opcoes(&[]).unwrap();
        assert!(!opcoes.executar);
        assert_eq!(opcoes.limite, 1000);
    }

    #[test]
    fn executar_e_limite_explicitos() {
        let args = ["--executar", "--limite", "5"].map(String::from);
        let opcoes = ler_opcoes(&args).unwrap();
        assert!(opcoes.executar);
        assert_eq!(opcoes.limite, 5);
        assert!(ler_opcoes(&["--limite".into(), "0".into()]).is_err());
        assert!(ler_opcoes(&["--apagar".into()]).is_err());
    }
}
