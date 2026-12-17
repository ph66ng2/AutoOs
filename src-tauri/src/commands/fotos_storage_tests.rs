use super::*;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;
use sqlx::postgres::PgPoolOptions;
use std::sync::atomic::{AtomicBool, Ordering};

const JPEG: &[u8] = &[
    0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F', b'I', b'F', 0, 1, 2, 3,
];
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR";

fn pool_sem_banco() -> PgPool {
    PgPoolOptions::new()
        .acquire_timeout(std::time::Duration::from_millis(500))
        .connect_lazy("postgres://ninguem@127.0.0.1:1/nada")
        .unwrap()
}

fn linha(id: i32, equipamento_id: i32, storage_path: &str) -> EquipamentoImagemRow {
    EquipamentoImagemRow {
        id,
        equipamento_id,
        categoria: "ENTRADA".into(),
        filename: "foto.jpg".into(),
        mime_type: "image/jpeg".into(),
        tamanho_bytes: 1,
        largura: None,
        altura: None,
        ordem: 0,
        observacao: None,
        storage_path: storage_path.into(),
        criado_em: None,
        atualizado_em: None,
        url_exibicao: None,
    }
}

// ─── Regras puras ──────────────────────────────────────────────────────────

#[test]
fn data_uri_de_jpeg_e_png_decodifica_pelo_conteudo() {
    let (tipo, bytes) = decodificar_data_uri(&data_uri("image/jpeg", JPEG)).unwrap();
    assert_eq!((tipo, bytes.as_slice()), ("image/jpeg", JPEG));
    // Tipo declarado errado: vale a assinatura do arquivo.
    let (tipo, _) = decodificar_data_uri(&data_uri("image/jpeg", PNG)).unwrap();
    assert_eq!(tipo, "image/png");
    assert!(eh_data_uri("DATA:image/png;base64,AAAA"));
}

#[test]
fn data_uri_invalida_e_recusada() {
    assert!(decodificar_data_uri("equipamento-imagens/1/2/a.jpg").is_err());
    assert!(decodificar_data_uri("data:image/jpeg,naoebase64").is_err());
    assert!(decodificar_data_uri("data:image/jpeg;base64,@@@").is_err());
    assert!(decodificar_data_uri(&data_uri("image/jpeg", b"GIF89a....")).is_err());
    assert!(decodificar_data_uri(&data_uri("image/jpeg", &[])).is_err());
    let grande = [JPEG, &vec![0u8; MAX_BYTES_FOTO]].concat();
    assert!(decodificar_data_uri(&data_uri("image/jpeg", &grande)).is_err());
    assert!(!eh_data_uri("dat"));
    assert!(!eh_data_uri("ção:"));
}

#[test]
fn caminhos_ficam_na_pasta_da_empresa_e_do_equipamento() {
    let novo = caminho_novo(7, 42, "image/jpeg");
    assert!(novo.starts_with("equipamento-imagens/7/42/") && novo.ends_with(".jpg"));
    assert!(caminho_valido(&novo, 7, 42));
    assert_ne!(novo, caminho_novo(7, 42, "image/jpeg"));
    assert!(caminho_novo(7, 42, "image/png").ends_with(".png"));

    let legado = caminho_legado(7, 42, 99, JPEG, "image/jpeg");
    assert_eq!(legado, caminho_legado(7, 42, 99, JPEG, "image/jpeg"));
    assert!(legado.starts_with("equipamento-imagens/7/42/legado-99-"));
    assert!(caminho_valido(&legado, 7, 42));

    for invalido in [
        "equipamento-imagens/8/42/a.jpg",
        "equipamento-imagens/7/43/a.jpg",
        "equipamento-imagens/7/42/../a.jpg",
        "equipamento-imagens/7/42/a.gif",
        "equipamento-imagens/7/42/sub/a.jpg",
        "equipamento-imagens/7/42/.jpg",
        "portal-documentos/7/42/a.jpg",
        "equipamento-imagens/7/420/a.jpg",
    ] {
        assert!(!caminho_valido(invalido, 7, 42), "{invalido}");
    }
}

#[test]
fn url_publica_legada_so_normaliza_projeto_e_pasta_da_foto() {
    let url = "https://abc.supabase.co/storage/v1/object/public/equipamento-imagens/7/42/foto.jpg";
    assert_eq!(
        caminho_de_url_publica(url, "https://abc.supabase.co", 7, 42).as_deref(),
        Some("equipamento-imagens/7/42/foto.jpg")
    );
    assert!(caminho_de_url_publica(url, "https://outro.supabase.co", 7, 42).is_none());
    assert!(caminho_de_url_publica(url, "https://abc.supabase.co", 8, 42).is_none());
    assert!(caminho_de_url_publica(
        "https://abc.supabase.co/storage/v1/object/public/equipamento-imagens/7/43/foto.jpg",
        "https://abc.supabase.co",
        7,
        42
    )
    .is_none());
}

#[test]
fn fixtures_jpeg_usados_pelo_qa_sao_data_uris_validas_e_distintas() {
    let fixtures = [
        "data:image/jpeg;base64,/9j/2Q==",
        "data:image/jpeg;base64,/9j/3Q==",
        "data:image/jpeg;base64,/9j/4Q==",
        "data:image/jpeg;base64,/9j/5Q==",
    ];
    let decodificados: Vec<_> = fixtures
        .iter()
        .map(|uri| decodificar_data_uri(uri).unwrap().1)
        .collect();
    assert!(decodificados
        .iter()
        .all(|bytes| bytes.starts_with(&[0xff, 0xd8, 0xff])));
    assert!(decodificados.windows(2).all(|par| par[0] != par[1]));
}

#[test]
fn projeto_supabase_vem_do_usuario_supavisor() {
    assert_eq!(
        crate::db::url_projeto_supabase_da_conexao(
            "postgres://postgres.abcdefghijklmnopqrst@aws-0-sa-east-1.pooler.supabase.com:5432/postgres"
        )
        .as_deref(),
        Some("https://abcdefghijklmnopqrst.supabase.co")
    );
    for sem_projeto in [
        "postgres://postgres@localhost:5432/autoos",
        "postgres://postgres@aws-0-sa-east-1.pooler.supabase.com:5432/postgres",
        "postgres://postgres.EVIL.x@aws-0-sa-east-1.pooler.supabase.com:5432/postgres",
        "nao-e-url",
    ] {
        assert_eq!(
            crate::db::url_projeto_supabase_da_conexao(sem_projeto),
            None,
            "{sem_projeto}"
        );
    }
}

#[test]
fn cliente_so_aceita_https_ou_loopback() {
    assert!(ClienteFotos::para_projeto("https://abc.supabase.co/").is_ok());
    assert!(ClienteFotos::para_projeto("http://127.0.0.1:9999").is_ok());
    assert!(ClienteFotos::para_projeto("http://abc.supabase.co").is_err());
    assert!(ClienteFotos::para_projeto("https://user@abc.supabase.co").is_err());
}

#[tokio::test]
async fn sem_storage_foto_nova_fica_como_data_uri_como_antes() {
    let pool = pool_sem_banco();
    let uri = data_uri("image/jpeg", JPEG);
    let foto = preparar_para_gravar(None, &pool, 1, 2, uri.clone(), &HashSet::new())
        .await
        .unwrap();
    assert_eq!(foto, FotoPreparada::mantida(uri));
}

#[tokio::test]
async fn foto_antiga_que_volta_da_tela_nao_e_migrada_sozinha() {
    let pool = pool_sem_banco();
    let antiga = data_uri("image/jpeg", JPEG);
    let existentes = HashSet::from([hash_hex(antiga.as_bytes())]);
    // Mesmo com cliente configurado (endereço que nem responde), nada é enviado.
    let cliente = ClienteFotos::para_projeto("http://127.0.0.1:1").unwrap();
    let foto = preparar_para_gravar(Some(&cliente), &pool, 1, 2, antiga.clone(), &existentes)
        .await
        .unwrap();
    assert_eq!(foto, FotoPreparada::mantida(antiga));
}

#[tokio::test]
async fn caminho_de_outra_empresa_ou_formato_estranho_e_recusado() {
    let pool = pool_sem_banco();
    let vazio = HashSet::new();
    for valor in [
        "equipamento-imagens/9/2/a.jpg",
        "https://exemplo.invalid/a.jpg",
        "../segredo",
    ] {
        assert!(
            preparar_para_gravar(None, &pool, 1, 2, valor.into(), &vazio)
                .await
                .is_err()
        );
    }
    let proprio = "equipamento-imagens/1/2/abc.jpg".to_string();
    assert_eq!(
        preparar_para_gravar(None, &pool, 1, 2, proprio.clone(), &vazio)
            .await
            .unwrap(),
        FotoPreparada::mantida(proprio)
    );
}

#[tokio::test]
async fn falha_do_storage_mantem_a_foto_no_banco() {
    let pool = pool_sem_banco();
    let cliente = ClienteFotos::para_projeto("http://127.0.0.1:1").unwrap();
    let uri = data_uri("image/png", PNG);
    // Banco inacessível: o tíquete falha e a foto fica como data URI.
    let foto = preparar_para_gravar(Some(&cliente), &pool, 1, 2, uri.clone(), &HashSet::new())
        .await
        .unwrap();
    assert_eq!(foto, FotoPreparada::mantida(uri));
}

#[tokio::test]
async fn foto_antiga_em_data_uri_e_exibida_sem_rede() {
    let pool = pool_sem_banco();
    let antiga = data_uri("image/jpeg", JPEG);
    let mut fotos = vec![linha(1, 2, &antiga)];
    let cliente = ClienteFotos::para_projeto("http://127.0.0.1:1").unwrap();
    preencher_exibicao_com(Some(&cliente), &pool, 1, &mut fotos).await;
    // A tela usa `url_exibicao ?? storage_path`: a data URI antiga segue intacta.
    assert_eq!(fotos[0].storage_path, antiga);
    assert_eq!(fotos[0].url_exibicao, None);
}

// ─── Com banco real + Edge Function falsa ──────────────────────────────────
// Rodam só com AUTOOS_FOTOS_TEST_DATABASE_URL apontando para um banco descartável com as
// migrations aplicadas (ex.: o `test_autoos` do ci_migrate). A função falsa consome os tíquetes
// pela função SQL real da 0075, então o teste cobre também a autorização no banco.

#[derive(Clone)]
struct FuncaoFalsa {
    pool: PgPool,
    base: String,
    objetos: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    corromper: Arc<AtomicBool>,
}

#[derive(serde::Deserialize)]
struct Acao {
    acao: String,
}

async fn usar(funcao: &FuncaoFalsa, headers: &HeaderMap, operacao: &str) -> Vec<String> {
    let Some(tiquete) = headers
        .get("x-autoos-tiquete")
        .and_then(|v| v.to_str().ok())
    else {
        return Vec::new();
    };
    sqlx::query_scalar("SELECT caminho FROM public.autoos_fotos_usar_tiquete($1, $2)")
        .bind(hash_hex(tiquete.as_bytes()))
        .bind(operacao)
        .fetch_all(&funcao.pool)
        .await
        .unwrap()
}

async fn funcao_falsa_post(
    State(funcao): State<FuncaoFalsa>,
    Query(acao): Query<Acao>,
    headers: HeaderMap,
    corpo: Bytes,
) -> (StatusCode, Json<Value>) {
    let operacao = match acao.acao.as_str() {
        "gravar" => "GRAVAR",
        "ler" => "LER",
        "apagar" => "APAGAR",
        _ => return (StatusCode::BAD_REQUEST, Json(json!({}))),
    };
    let caminhos = usar(&funcao, &headers, operacao).await;
    if caminhos.is_empty() && operacao != "APAGAR" {
        return (StatusCode::FORBIDDEN, Json(json!({ "erro": "tíquete" })));
    }
    let mut objetos = funcao.objetos.lock().unwrap();
    match operacao {
        "GRAVAR" => {
            let mut conteudo = corpo.to_vec();
            if funcao.corromper.load(Ordering::SeqCst) {
                conteudo.push(0);
            }
            objetos.insert(caminhos[0].clone(), conteudo);
            (StatusCode::OK, Json(json!({ "caminho": caminhos[0] })))
        }
        "LER" => {
            let urls: serde_json::Map<String, Value> = caminhos
                .iter()
                .filter(|c| objetos.contains_key(*c))
                .map(|c| {
                    (
                        c.clone(),
                        json!(format!(
                            "{}/storage/v1/object/sign/{c}?token=t",
                            funcao.base
                        )),
                    )
                })
                .collect();
            (StatusCode::OK, Json(json!({ "urls": urls })))
        }
        _ => {
            for caminho in &caminhos {
                objetos.remove(caminho);
            }
            (StatusCode::OK, Json(json!({ "apagados": caminhos.len() })))
        }
    }
}

async fn funcao_falsa_get(
    State(funcao): State<FuncaoFalsa>,
    Path(caminho): Path<String>,
) -> Result<Vec<u8>, StatusCode> {
    funcao
        .objetos
        .lock()
        .unwrap()
        .get(&caminho)
        .cloned()
        .ok_or(StatusCode::NOT_FOUND)
}

async fn subir_funcao_falsa(pool: PgPool) -> (FuncaoFalsa, ClienteFotos) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let funcao = FuncaoFalsa {
        pool,
        base: base.clone(),
        objetos: Default::default(),
        corromper: Default::default(),
    };
    let app = Router::new()
        .route("/functions/v1/fotos-equipamento", post(funcao_falsa_post))
        .route("/storage/v1/object/sign/*caminho", get(funcao_falsa_get))
        .with_state(funcao.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (funcao, ClienteFotos::para_projeto(&base).unwrap())
}

async fn banco_de_teste() -> Option<(PgPool, i32, i32)> {
    let url = std::env::var("AUTOOS_FOTOS_TEST_DATABASE_URL").ok()?;
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .unwrap();
    let empresa_id: i32 = sqlx::query_scalar(
        "INSERT INTO empresas (nome, email, status) VALUES ('Fotos teste', $1, 'ativo') RETURNING id",
    )
    .bind(format!("fotos-{}@teste.invalid", uuid::Uuid::new_v4().simple()))
    .fetch_one(&pool)
    .await
    .unwrap();
    let equipamento_id: i32 = sqlx::query_scalar(
        "INSERT INTO equipamentos (serial_number, marca, modelo, tipo, status, defeito_relatado,
             data_entrada, cliente_nome, empresa_id)
         VALUES ('FOTO-TESTE', 'T', 'M', 'IMPRESSORA', 'RECEBIDO', 'teste', CURRENT_DATE, 'Cliente', $1)
         RETURNING id",
    )
    .bind(empresa_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    Some((pool, empresa_id, equipamento_id))
}

#[tokio::test]
async fn tiquete_foto_vincula_empresa_e_equipamento_e_cascateia() {
    let Some((pool, empresa_id, equipamento_id)) = banco_de_teste().await else {
        return;
    };
    sqlx::query(
        "INSERT INTO autoos_privado.tiquetes_fotos_storage
         (tiquete_hash, empresa_id, equipamento_id, operacao, caminhos, expira_em)
         VALUES ($1, $2, $3, 'LER', ARRAY['equipamento-imagens/' || $2::text || '/' || $3::text || '/a.jpg'], now() + interval '5 minutes')"
    )
    .bind(hash_hex(uuid::Uuid::new_v4().as_bytes()))
    .bind(empresa_id)
    .bind(equipamento_id)
    .execute(&pool).await.unwrap();

    let outra_empresa: i32 = sqlx::query_scalar(
        "INSERT INTO empresas (nome, email, status) VALUES ('Fotos empresa cruzada', $1, 'ativo') RETURNING id"
    )
    .bind(format!("fotos-cruzada-{}@teste.invalid", uuid::Uuid::new_v4().simple()))
    .fetch_one(&pool).await.unwrap();
    let empresa_errada = sqlx::query(
        "INSERT INTO autoos_privado.tiquetes_fotos_storage
         (tiquete_hash, empresa_id, equipamento_id, operacao, caminhos, expira_em)
         VALUES ($1, $2, $3, 'LER', ARRAY['x'], now() + interval '5 minutes')",
    )
    .bind(hash_hex(uuid::Uuid::new_v4().as_bytes()))
    .bind(outra_empresa)
    .bind(equipamento_id)
    .execute(&pool)
    .await;
    assert!(
        empresa_errada.is_err(),
        "FK deve rejeitar empresa que não corresponde ao equipamento"
    );

    sqlx::query("DELETE FROM equipamentos WHERE id = $1")
        .bind(equipamento_id)
        .execute(&pool)
        .await
        .unwrap();
    let restantes: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM autoos_privado.tiquetes_fotos_storage WHERE equipamento_id = $1",
    )
    .bind(equipamento_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(restantes, 0);
    sqlx::query("DELETE FROM empresas WHERE id = $1")
        .bind(outra_empresa)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM empresas WHERE id = $1")
        .bind(empresa_id)
        .execute(&pool)
        .await
        .unwrap();
}

async fn limpar(pool: &PgPool, empresa_id: i32, equipamento_id: i32) {
    sqlx::query("DELETE FROM equipamento_imagens WHERE equipamento_id = $1")
        .bind(equipamento_id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM equipamentos WHERE id = $1")
        .bind(equipamento_id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM empresas WHERE id = $1")
        .bind(empresa_id)
        .execute(pool)
        .await
        .unwrap();
}

async fn inserir_foto(
    pool: &PgPool,
    empresa_id: i32,
    equipamento_id: i32,
    storage_path: &str,
) -> i32 {
    sqlx::query_scalar(
        "INSERT INTO equipamento_imagens (equipamento_id, categoria, filename, mime_type,
             tamanho_bytes, ordem, storage_path, empresa_id)
         VALUES ($1, 'ENTRADA', 'foto.jpg', 'image/jpeg', 1, 0, $2, $3) RETURNING id",
    )
    .bind(equipamento_id)
    .bind(storage_path)
    .bind(empresa_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn upload_novo_vai_para_o_bucket_e_volta_para_exibicao() {
    let Some((pool, empresa_id, equipamento_id)) = banco_de_teste().await else {
        return;
    };
    let (funcao, cliente) = subir_funcao_falsa(pool.clone()).await;
    let uri = data_uri("image/jpeg", JPEG);

    let foto = preparar_para_gravar(
        Some(&cliente),
        &pool,
        empresa_id,
        equipamento_id,
        uri.clone(),
        &HashSet::new(),
    )
    .await
    .unwrap();
    assert!(foto.enviada);
    assert!(caminho_valido(
        &foto.storage_path,
        empresa_id,
        equipamento_id
    ));
    assert_eq!(foto.tamanho_bytes, Some(JPEG.len() as i32));
    assert_eq!(
        funcao
            .objetos
            .lock()
            .unwrap()
            .get(&foto.storage_path)
            .unwrap(),
        JPEG
    );

    // Exibição: sem cache, baixa pelo link assinado e devolve a data URI.
    tirar_do_cache(&foto.storage_path);
    let id = inserir_foto(&pool, empresa_id, equipamento_id, &foto.storage_path).await;
    let mut fotos = vec![linha(id, equipamento_id, &foto.storage_path)];
    preencher_exibicao_com(Some(&cliente), &pool, empresa_id, &mut fotos).await;
    assert_eq!(fotos[0].url_exibicao.as_deref(), Some(uri.as_str()));

    // A foto ainda está no banco: apagar não remove do bucket.
    cliente
        .apagar(
            &pool,
            empresa_id,
            equipamento_id,
            &[foto.storage_path.clone()],
        )
        .await
        .unwrap();
    assert!(funcao
        .objetos
        .lock()
        .unwrap()
        .contains_key(&foto.storage_path));
    // Saiu do banco: agora sai do bucket.
    sqlx::query("DELETE FROM equipamento_imagens WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    cliente
        .apagar(
            &pool,
            empresa_id,
            equipamento_id,
            &[foto.storage_path.clone()],
        )
        .await
        .unwrap();
    assert!(!funcao
        .objetos
        .lock()
        .unwrap()
        .contains_key(&foto.storage_path));

    limpar(&pool, empresa_id, equipamento_id).await;
}

#[tokio::test]
async fn tiquete_e_de_uso_unico_e_preso_a_empresa_e_equipamento() {
    let Some((pool, empresa_id, equipamento_id)) = banco_de_teste().await else {
        return;
    };
    let (_funcao, cliente) = subir_funcao_falsa(pool.clone()).await;
    let caminho = caminho_novo(empresa_id, equipamento_id, "image/jpeg");

    let tiquete = cliente
        .emitir_tiquete(&pool, empresa_id, equipamento_id, "LER", &[caminho.clone()])
        .await
        .unwrap();
    let usar = |operacao: &'static str| {
        let pool = pool.clone();
        let hash = hash_hex(tiquete.as_bytes());
        async move {
            sqlx::query_scalar::<_, String>(
                "SELECT caminho FROM public.autoos_fotos_usar_tiquete($1, $2)",
            )
            .bind(hash)
            .bind(operacao)
            .fetch_all(&pool)
            .await
            .unwrap()
        }
    };
    assert!(
        usar("GRAVAR").await.is_empty(),
        "operação diferente não consome"
    );
    assert_eq!(usar("LER").await, [caminho.clone()]);
    assert!(usar("LER").await.is_empty(), "segunda vez não vale");

    // Equipamento de outra empresa ou caminho fora da pasta: o banco recusa emitir.
    assert!(cliente
        .emitir_tiquete(
            &pool,
            empresa_id + 100_000,
            equipamento_id,
            "LER",
            &[caminho.clone()]
        )
        .await
        .is_err());
    assert!(cliente
        .emitir_tiquete(
            &pool,
            empresa_id,
            equipamento_id,
            "LER",
            &[format!(
                "equipamento-imagens/{}/{equipamento_id}/a.jpg",
                empresa_id + 1
            )]
        )
        .await
        .is_err());
    assert!(cliente
        .emitir_tiquete(
            &pool,
            empresa_id,
            equipamento_id,
            "GRAVAR",
            &[
                caminho.clone(),
                caminho_novo(empresa_id, equipamento_id, "image/png")
            ]
        )
        .await
        .is_err());

    limpar(&pool, empresa_id, equipamento_id).await;
}

#[tokio::test]
async fn migracao_de_data_uri_e_idempotente_e_so_troca_depois_de_verificar() {
    let Some((pool, empresa_id, equipamento_id)) = banco_de_teste().await else {
        return;
    };
    let (funcao, cliente) = subir_funcao_falsa(pool.clone()).await;
    let antiga = data_uri("image/png", PNG);
    let boa = inserir_foto(&pool, empresa_id, equipamento_id, &antiga).await;
    let quebrada = inserir_foto(
        &pool,
        empresa_id,
        equipamento_id,
        "data:image/jpeg;base64,@@",
    )
    .await;
    let storage_path = |id: i32| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>(
                "SELECT storage_path FROM equipamento_imagens WHERE id = $1",
            )
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    let so_desta_os = |relatorio: &RelatorioMigracaoFotos, prefixo: &str| {
        relatorio
            .planejadas
            .iter()
            .filter(|p| p.contains(prefixo))
            .count()
    };
    let prefixo = format!("equipamento-imagens/{empresa_id}/{equipamento_id}/");

    // Simulação: planeja, não envia, não altera.
    let simulacao = migrar_fotos_data_uri(&pool, &cliente, false, 100_000)
        .await
        .unwrap();
    assert_eq!(so_desta_os(&simulacao, &prefixo), 1);
    assert!(simulacao
        .erros
        .iter()
        .any(|e| e.contains(&format!("foto {quebrada}:"))));
    assert!(funcao.objetos.lock().unwrap().is_empty());
    assert_eq!(storage_path(boa).await, antiga);

    // Storage devolve conteúdo diferente: a linha não muda.
    funcao.corromper.store(true, Ordering::SeqCst);
    let corrompida = migrar_fotos_data_uri(&pool, &cliente, true, 100_000)
        .await
        .unwrap();
    assert!(corrompida
        .erros
        .iter()
        .any(|e| e.contains(&format!("foto {boa}: conteúdo"))));
    assert_eq!(storage_path(boa).await, antiga);
    funcao.corromper.store(false, Ordering::SeqCst);

    // Execução: sobe, verifica e troca; a quebrada fica como está, com erro.
    let execucao = migrar_fotos_data_uri(&pool, &cliente, true, 100_000)
        .await
        .unwrap();
    let caminho = storage_path(boa).await;
    assert_eq!(
        caminho,
        caminho_legado(empresa_id, equipamento_id, boa, PNG, "image/png")
    );
    assert_eq!(funcao.objetos.lock().unwrap().get(&caminho).unwrap(), PNG);
    assert!(execucao.migradas >= 1);
    assert!(execucao
        .erros
        .iter()
        .any(|e| e.contains(&format!("foto {quebrada}:"))));
    assert_eq!(storage_path(quebrada).await, "data:image/jpeg;base64,@@");
    let tamanho: i32 =
        sqlx::query_scalar("SELECT tamanho_bytes FROM equipamento_imagens WHERE id = $1")
            .bind(boa)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(tamanho, PNG.len() as i32);

    // Repetir não mexe no que já foi migrado.
    let repeticao = migrar_fotos_data_uri(&pool, &cliente, true, 100_000)
        .await
        .unwrap();
    assert!(!repeticao
        .planejadas
        .iter()
        .any(|p| p.contains(&format!("foto {boa} "))));
    assert_eq!(storage_path(boa).await, caminho);
    assert_eq!(funcao.objetos.lock().unwrap().len(), 1);

    // A foto migrada é exibida igual à antiga.
    tirar_do_cache(&caminho);
    let mut fotos = vec![linha(boa, equipamento_id, &caminho)];
    preencher_exibicao_com(Some(&cliente), &pool, empresa_id, &mut fotos).await;
    assert_eq!(fotos[0].url_exibicao.as_deref(), Some(antiga.as_str()));

    limpar(&pool, empresa_id, equipamento_id).await;
}
