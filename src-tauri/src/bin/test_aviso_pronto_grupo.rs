//! Integração do aviso de pronto agrupado (solicitar_aviso_pronto_grupo). Executar somente em
//! autoos_stock_test* com migrations aplicadas. Evolution fake em loopback; nada real é enviado.
#[path = "../commands/mod.rs"] mod commands;
#[path = "../db.rs"] mod db;
#[path = "../test_support/memory_keyring.rs"] mod memory_keyring;
use anyhow::{anyhow, Result};
use commands::envio_whatsapp::{solicitar_aviso_pronto_grupo, ResultadoEnvioWhatsapp, SolicitarAvisoProntoGrupo, VersaoAvisoPronto};
use commands::types::*;
use commands::{auth, whatsapp};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Fake {
    modo: AtomicU8, // 0 ok · 1 HTTP 500 · 2 HTTP 400 · 3 ok lento
    requisicoes: AtomicUsize,
    corpos: Mutex<Vec<String>>,
}

fn atender(mut stream: TcpStream, fake: Arc<Fake>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 2048];
    let corpo = loop {
        let Ok(lidos) = stream.read(&mut chunk) else { return };
        if lidos == 0 { return }
        buffer.extend_from_slice(&chunk[..lidos]);
        let Some(fim) = buffer.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
        let cabecalho = String::from_utf8_lossy(&buffer[..fim]).to_lowercase();
        let tamanho = cabecalho.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
        if buffer.len() >= fim + 4 + tamanho {
            break String::from_utf8_lossy(&buffer[fim + 4..fim + 4 + tamanho]).to_string();
        }
    };
    fake.requisicoes.fetch_add(1, Ordering::SeqCst);
    fake.corpos.lock().unwrap().push(corpo);
    let modo = fake.modo.load(Ordering::SeqCst);
    if modo == 3 { std::thread::sleep(Duration::from_millis(600)); }
    let resposta = match modo {
        1 => "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfail".to_string(),
        2 => "HTTP/1.1 400 Bad Request\r\nContent-Length: 6\r\nConnection: close\r\n\r\ninvalid".to_string(),
        _ => {
            let json = r#"{"key":{"id":"MSG-123"}}"#;
            format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", json.len(), json)
        }
    };
    let _ = stream.write_all(resposta.as_bytes());
}

fn iniciar_servidor(fake: Arc<Fake>) -> Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let porta = listener.local_addr()?.port();
    std::thread::spawn(move || {
        for conexao in listener.incoming().flatten() {
            let fake = Arc::clone(&fake);
            std::thread::spawn(move || atender(conexao, fake));
        }
    });
    Ok(format!("http://127.0.0.1:{porta}/send"))
}

async fn lote(pool: &sqlx::PgPool, cliente: i32, ids: &[i32], retentar: bool) -> Result<ResultadoEnvioWhatsapp, String> {
    let mut equipamentos = Vec::new();
    for id in ids {
        let atualizado_em: Option<String> = sqlx::query_scalar("SELECT atualizado_em::TEXT FROM equipamentos WHERE id = $1")
            .bind(id).fetch_one(pool).await.map_err(|e| e.to_string())?;
        equipamentos.push(VersaoAvisoPronto { id: *id, atualizado_em });
    }
    solicitar_aviso_pronto_grupo(SolicitarAvisoProntoGrupo { equipamentos, cliente_id: cliente, telefone: TELEFONE.into(), retentar }).await
}

const TELEFONE: &str = "71991112222";

#[tokio::main]
async fn main() -> Result<()> {
    let url = std::env::var("AUTOOS_STOCK_TEST_DATABASE_URL")?;
    let guard = sqlx::PgPool::connect(&url).await?;
    let nome: String = sqlx::query_scalar("SELECT current_database()").fetch_one(&guard).await?;
    assert!(nome.starts_with("autoos_stock_test"));
    std::env::set_var("DATABASE_URL", url);
    memory_keyring::install();
    let pool = db::init_database().await?;

    let sufixo = chrono::Utc::now().timestamp_nanos_opt().unwrap().to_string();
    let empresa: i32 = sqlx::query_scalar("INSERT INTO empresas(nome,email,status) VALUES ('Grupo',$1,'ativo') RETURNING id")
        .bind(format!("grupo-{sufixo}@example.test")).fetch_one(&pool).await?;
    let permissoes = [auth::PERMISSION_COMMUNICATION_SETTINGS, auth::PERMISSION_MANAGE_STATUS_LINKS, auth::PERMISSION_FINANCIAL_ACTIONS];
    let perfil: i32 = sqlx::query_scalar("INSERT INTO security_profiles(nome,role,permissions,empresa_id,ativo,is_default) VALUES ($1,'ADMIN',$2,$3,true,false) RETURNING id")
        .bind(format!("Grupo {sufixo}")).bind(serde_json::to_string(&permissoes)?).bind(empresa).fetch_one(&pool).await?;
    auth::store_profile_pin(perfil, "1357").map_err(|e| anyhow!(e))?;
    auth::set_active_security_profile(perfil, "1357".into(), Some("1357".into())).await.map_err(|e| anyhow!(e))?;
    auth::unlock_sensitive_access("1357".into()).await.map_err(|e| anyhow!(e))?;

    let fake = Arc::new(Fake::default());
    let api_url = iniciar_servidor(Arc::clone(&fake))?;
    whatsapp::salvar_config_whatsapp(WhatsappConfigInput { provider: "EVOLUTION".into(), api_url, token: Some("token-grupo".into()) })
        .await.map_err(|e| anyhow!(e))?;
    sqlx::query("INSERT INTO portal_config_empresa (empresa_id, portal_enabled, respostas_enabled) VALUES ($1, FALSE, TRUE) ON CONFLICT (empresa_id) DO UPDATE SET portal_enabled = FALSE, respostas_enabled = TRUE").bind(empresa).execute(&pool).await?;
    let cliente: i32 = sqlx::query_scalar("INSERT INTO clientes(nome, empresa_id) VALUES ('Maria', $1) RETURNING id").bind(empresa).fetch_one(&pool).await?;

    let novo = |tag: &'static str| {
        let pool = pool.clone();
        let sufixo = sufixo.clone();
        async move {
            let id: i32 = sqlx::query_scalar("INSERT INTO equipamentos(serial_number,marca,modelo,tipo,data_entrada,defeito_relatado,empresa_id,status,cliente_id,cliente_nome,cliente_telefone,valor_orcamento) VALUES ($1,'Zebra','ZT230','Impressora','2026-10-01','Teste',$2,'PRONTO',$3,'Maria',$4,90) RETURNING id")
                .bind(format!("{tag}-{sufixo}")).bind(empresa).bind(cliente).bind(TELEFONE).fetch_one(&pool).await?;
            anyhow::Ok(id)
        }
    };
    let tentativas = |eq: i32| {
        let pool = pool.clone();
        async move {
            let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM envios_whatsapp_tentativas t JOIN envios_whatsapp_pedidos p ON p.id = t.pedido_id WHERE p.equipamento_id = $1").bind(eq).fetch_one(&pool).await?;
            anyhow::Ok(n)
        }
    };
    let requisicoes = || fake.requisicoes.load(Ordering::SeqCst);

    // 1. Lote de 3 OS: uma só chamada ao provedor, uma tentativa ENVIADA por OS, texto com as 3.
    let (a, b, c) = (novo("A").await?, novo("B").await?, novo("C").await?);
    let r = lote(&pool, cliente, &[c, a, b], false).await.map_err(|e| anyhow!(e))?;
    assert_eq!(r.estado, "ENVIADA", "{r:?}");
    assert_eq!(requisicoes(), 1, "um lote = uma chamada");
    let corpo = fake.corpos.lock().unwrap()[0].clone();
    assert!(corpo.contains("5571991112222"));
    for id in [a, b, c] { assert!(corpo.contains(&format!("OS #{id}")), "{corpo}"); }
    for id in [a, b, c] {
        let estado: String = sqlx::query_scalar("SELECT t.estado FROM envios_whatsapp_tentativas t JOIN envios_whatsapp_pedidos p ON p.id = t.pedido_id WHERE p.equipamento_id = $1").bind(id).fetch_one(&pool).await?;
        assert_eq!(estado, "ENVIADA");
    }

    // 2. Repetir o mesmo lote não reenvia, nem com retentar (ENVIADA nunca é recolocada).
    let r = lote(&pool, cliente, &[a, b, c], false).await.map_err(|e| anyhow!(e))?;
    assert_eq!(r.estado, "FALHOU");
    assert!(r.mensagem.unwrap().contains("já foi solicitado"));
    assert!(lote(&pool, cliente, &[a, b, c], true).await.is_err());
    assert_eq!(requisicoes(), 1);

    // 3. Dois lotes idênticos ao mesmo tempo: só um chama o provedor.
    fake.modo.store(3, Ordering::SeqCst);
    let (d, e) = (novo("D").await?, novo("E").await?);
    let antes = requisicoes();
    let concorrente = [d, e];
    let (x, y) = tokio::join!(
        lote(&pool, cliente, &concorrente, false),
        lote(&pool, cliente, &concorrente, false)
    );
    let mut estados = [x.map_err(|e| anyhow!(e))?.estado, y.map_err(|e| anyhow!(e))?.estado];
    estados.sort();
    assert_eq!(estados, ["ENVIADA".to_string(), "FALHOU".to_string()]);
    assert_eq!(requisicoes() - antes, 1);

    // 4. Lotes sobrepostos {f,g} e {g,h}: sem deadlock e a OS g sai uma única vez.
    let (f, g, h) = (novo("F").await?, novo("G").await?, novo("H").await?);
    let antes = requisicoes();
    let primeiro_lote = [f, g];
    let segundo_lote = [g, h];
    let (x, y) = tokio::join!(
        lote(&pool, cliente, &primeiro_lote, false),
        lote(&pool, cliente, &segundo_lote, false)
    );
    let (x, y) = (x.map_err(|e| anyhow!(e))?, y.map_err(|e| anyhow!(e))?);
    assert_eq!(requisicoes() - antes, 1, "{x:?} {y:?}");
    assert_eq!(tentativas(g).await?, 1);
    assert_eq!([x.estado.as_str(), y.estado.as_str()].iter().filter(|s| **s == "ENVIADA").count(), 1);
    fake.modo.store(0, Ordering::SeqCst);

    // 5. Falha definitiva (HTTP 400) seguida de UMA retentativa explícita.
    fake.modo.store(2, Ordering::SeqCst);
    let (i, j) = (novo("I").await?, novo("J").await?);
    let antes = requisicoes();
    assert_eq!(lote(&pool, cliente, &[i, j], false).await.map_err(|e| anyhow!(e))?.estado, "FALHOU");
    assert_eq!(requisicoes() - antes, 1);
    // Sem retentar continua bloqueado e sem chamada.
    assert_eq!(lote(&pool, cliente, &[i, j], false).await.map_err(|e| anyhow!(e))?.estado, "FALHOU");
    assert_eq!(requisicoes() - antes, 1);
    fake.modo.store(0, Ordering::SeqCst);
    let r = lote(&pool, cliente, &[i, j], true).await.map_err(|e| anyhow!(e))?;
    assert_eq!(r.estado, "ENVIADA", "{r:?}");
    assert_eq!(requisicoes() - antes, 2);
    for id in [i, j] {
        assert_eq!(tentativas(id).await?, 2);
        let origem: String = sqlx::query_scalar("SELECT t.origem FROM envios_whatsapp_tentativas t JOIN envios_whatsapp_pedidos p ON p.id = t.pedido_id WHERE p.equipamento_id = $1 AND t.numero = 2").bind(id).fetch_one(&pool).await?;
        assert_eq!(origem, "REENVIO_MANUAL");
    }
    // Depois de enviada, retentar de novo não reenvia.
    assert!(lote(&pool, cliente, &[i, j], true).await.is_err());
    assert_eq!(requisicoes() - antes, 2);

    // 6. Conjunto misto (uma OS FALHOU, outra nova) não é retentado: nada é gravado nem enviado.
    fake.modo.store(2, Ordering::SeqCst);
    let (k, l) = (novo("K").await?, novo("L").await?);
    assert_eq!(lote(&pool, cliente, &[k], false).await.map_err(|e| anyhow!(e))?.estado, "FALHOU");
    fake.modo.store(0, Ordering::SeqCst);
    let antes = requisicoes();
    assert!(lote(&pool, cliente, &[k, l], true).await.is_err());
    assert_eq!((requisicoes() - antes, tentativas(k).await?, tentativas(l).await?), (0, 1, 0));

    // 7. Modo CENTRAL: o lote não envia, não usa template e não grava pedido nem tentativa.
    sqlx::query("INSERT INTO envio_whatsapp_config_empresa(empresa_id, modo, provedor, evolution_api_url) VALUES ($1, 'CENTRAL', 'EVOLUTION', 'https://evolution.test/send')").bind(empresa).execute(&pool).await?;
    let (m, n) = (novo("M").await?, novo("N").await?);
    let antes = requisicoes();
    let r = lote(&pool, cliente, &[m, n], false).await.map_err(|e| anyhow!(e))?;
    assert_eq!(r.estado, "FALHOU", "{r:?}");
    assert!(r.mensagem.unwrap().contains("Abrir no WhatsApp"));
    assert_eq!(requisicoes() - antes, 0);
    let pedidos: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM envios_whatsapp_pedidos WHERE equipamento_id = ANY($1)").bind(vec![m, n]).fetch_one(&pool).await?;
    assert_eq!((pedidos, tentativas(m).await?, tentativas(n).await?), (0, 0, 0));

    println!("OK: aviso agrupado — lote 1 chamada, repetido, concorrente, sobreposto, falha→retentativa única, conjunto misto e CENTRAL sem envio.");
    Ok(())
}
