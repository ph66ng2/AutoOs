use super::*;
use crate::commands::notas_fiscais_storage::ArmazenamentoEmMemoria;
use crate::commands::notas_fiscais_xml::valor_normalizado;
use sqlx::postgres::PgPoolOptions;
use std::sync::atomic::Ordering;

const NFE_400: &[u8] = include_bytes!("../../tests/fixtures/notas_fiscais/nfe_400_proc.xml");
const NFE_ANTIGA: &[u8] = include_bytes!("../../tests/fixtures/notas_fiscais/nfe_310_dEmi.xml");
const NFSE: &[u8] = include_bytes!("../../tests/fixtures/notas_fiscais/nfse_nacional.xml");
const CHAVE: &str = "35241111222333000181550010000123451123456784";
const PDF: &[u8] = b"%PDF-1.7\n1 0 obj<<>>endobj\ntrailer<<>>\n%%EOF";

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn pool_sem_banco() -> PgPool {
    PgPoolOptions::new()
        .acquire_timeout(std::time::Duration::from_millis(500))
        .connect_lazy("postgres://ninguem@127.0.0.1:1/nada")
        .unwrap()
}

// ─── Parser do XML ──────────────────────────────────────────────────────────

#[test]
fn nfe_400_real_anonimizada_preenche_todos_os_campos() {
    let dados = ler_xml_nota(NFE_400).unwrap();
    assert_eq!(
        dados,
        DadosXmlNota {
            tipo_documento: "NFE".into(),
            numero: Some("12345".into()),
            serie: Some("1".into()),
            chave_acesso: Some(CHAVE.into()),
            valor_total: Some("467.40".into()),
            data_emissao: Some("2024-11-18".into()),
            emitente_nome: Some("FORNECEDOR EXEMPLO DE ETIQUETAS LTDA".into()),
            emitente_documento: Some("11222333000181".into()),
            avisos: vec![],
        }
    );
}

#[test]
fn nfe_de_layout_antigo_usa_d_emi_e_cpf_do_emitente() {
    let dados = ler_xml_nota(NFE_ANTIGA).unwrap();
    assert_eq!(dados.numero.as_deref(), Some("456"));
    assert_eq!(dados.data_emissao.as_deref(), Some("2009-05-10"));
    assert_eq!(dados.valor_total.as_deref(), Some("1500.00"));
    assert_eq!(dados.emitente_documento.as_deref(), Some("12345678909"));
    assert_eq!(dados.emitente_nome.as_deref(), Some("PRESTADOR ANTIGO"));
    assert_eq!(
        dados.chave_acesso.as_deref(),
        Some("29090511222333000181550010000004561000001235")
    );
}

#[test]
fn chave_so_no_protocolo_tambem_vale() {
    let xml = String::from_utf8(NFE_400.to_vec())
        .unwrap()
        .replace(&format!("Id=\"NFe{CHAVE}\""), "Id=\"X\"");
    let dados = ler_xml_nota(xml.as_bytes()).unwrap();
    assert_eq!(dados.chave_acesso.as_deref(), Some(CHAVE));
}

#[test]
fn chave_com_dv_errado_e_descartada_com_aviso() {
    let errada = format!("{}5", &CHAVE[..43]);
    assert!(!chave_acesso_valida(&errada));
    let xml = String::from_utf8(NFE_400.to_vec()).unwrap().replace(CHAVE, &errada);
    let dados = ler_xml_nota(xml.as_bytes()).unwrap();
    assert_eq!(dados.chave_acesso, None);
    assert_eq!(dados.avisos.len(), 1);
    // O resto continua preenchido: o operador só corrige a chave.
    assert_eq!(dados.numero.as_deref(), Some("12345"));
}

#[test]
fn chave_de_acesso_valida_44_digitos_e_modulo_11() {
    assert!(chave_acesso_valida(CHAVE));
    assert!(chave_acesso_valida("29090511222333000181550010000004561000001235"));
    assert!(!chave_acesso_valida(&CHAVE[..43]));
    assert!(!chave_acesso_valida(&format!("{CHAVE}1")));
    assert!(!chave_acesso_valida(&CHAVE.replace('3', "a")));
    for dv in 0..10 {
        let candidata = format!("{}{dv}", &CHAVE[..43]);
        assert_eq!(chave_acesso_valida(&candidata), dv == 4);
    }
}

#[test]
fn xml_invalido_ou_que_nao_e_nota_vira_aviso() {
    assert!(ler_xml_nota(b"isto nao e xml").is_err());
    assert!(ler_xml_nota(b"<a><b></a>").is_err());
    let outro = ler_xml_nota(b"<?xml version=\"1.0\"?><pedido><numero>1</numero></pedido>");
    assert!(outro.unwrap_err().contains("não é de uma NF-e"));
    assert!(ler_xml_nota(b"").is_err());
}

#[test]
fn xxe_e_doctype_sao_recusados_sem_ler_nada() {
    let xxe = br#"<?xml version="1.0"?>
<!DOCTYPE nfeProc [<!ENTITY xxe SYSTEM "file:///etc/passwd">]>
<nfeProc><NFe><infNFe><emit><xNome>&xxe;</xNome></emit></infNFe></NFe></nfeProc>"#;
    let erro = ler_xml_nota(xxe).unwrap_err();
    assert!(erro.contains("DOCTYPE"), "{erro}");

    let bomba = br#"<?xml version="1.0"?><!DOCTYPE lolz [<!ENTITY lol "lol"><!ENTITY lol2 "&lol;&lol;">]><nfeProc>&lol2;</nfeProc>"#;
    assert!(ler_xml_nota(bomba).is_err());

    // Sem DOCTYPE, entidade desconhecida também não é resolvida.
    let sem_dtd = b"<nfeProc><NFe><infNFe><emit><xNome>&xxe;</xNome></emit></infNFe></NFe></nfeProc>";
    assert!(ler_xml_nota(sem_dtd).is_err());
}

#[test]
fn xml_grande_ou_profundo_e_recusado() {
    let grande = vec![b' '; MAX_BYTES_ARQUIVO + 1];
    assert!(ler_xml_nota(&grande).unwrap_err().contains("10 MB"));
    let profundo = format!("<nfeProc>{}{}</nfeProc>", "<a>".repeat(100), "</a>".repeat(100));
    assert!(ler_xml_nota(profundo.as_bytes()).is_err());
}

#[test]
fn nfse_padrao_nacional_e_lida_como_melhor_esforco() {
    let dados = ler_xml_nota(NFSE).unwrap();
    assert_eq!(dados.tipo_documento, "NFSE");
    assert_eq!(dados.numero.as_deref(), Some("77"));
    assert_eq!(dados.serie.as_deref(), Some("900"));
    assert_eq!(dados.data_emissao.as_deref(), Some("2024-12-01"));
    assert_eq!(dados.valor_total.as_deref(), Some("1000.00"));
    assert_eq!(dados.emitente_documento.as_deref(), Some("11222333000181"));
    assert_eq!(
        dados.emitente_nome.as_deref(),
        Some("PRESTADORA DE SERVICOS EXEMPLO LTDA")
    );
    assert_eq!(dados.chave_acesso, None);
}

#[test]
fn valores_do_xml_sao_normalizados_sem_float() {
    assert_eq!(valor_normalizado("467.4").as_deref(), Some("467.40"));
    assert_eq!(valor_normalizado("10").as_deref(), Some("10.00"));
    assert_eq!(valor_normalizado("0.05").as_deref(), Some("0.05"));
    assert_eq!(valor_normalizado("1,50"), None);
    assert_eq!(valor_normalizado("-3.00"), None);
    assert_eq!(valor_normalizado("1.234"), None);
}

// ─── Permissões ─────────────────────────────────────────────────────────────

fn perfil(role: &str, permissoes: &[&str]) -> SecurityProfileSummary {
    SecurityProfileSummary {
        id: 1,
        nome: role.into(),
        role: role.into(),
        permissions: permissoes.iter().map(|p| p.to_string()).collect(),
        ativo: true,
        ..Default::default()
    }
}

#[test]
fn financeiro_e_administrador_anexam_e_apagam() {
    // Modelos de src/lib/profile-presets.ts.
    let financeiro = perfil(
        "FINANCEIRO",
        &["FINANCIAL_ACTIONS", "PREPARE_QUOTES", "VIEW_EXPENSES", "MANAGE_STATUS_LINKS"],
    );
    let admin = perfil("ADMIN", &[]);
    for p in [&financeiro, &admin] {
        assert!(pode_ver_notas(p), "{}", p.role);
        assert!(pode_gerenciar_notas(p), "{}", p.role);
    }
}

#[test]
fn tecnico_recepcao_e_outros_sao_recusados() {
    let tecnico = perfil(
        "TECNICO",
        &["STOCK_CONTROL", "PREPARE_QUOTES", "MANAGE_STATUS_LINKS", "FINANCIAL_ACTIONS"],
    );
    let recepcao = perfil("ATENDENTE", &["MANAGE_STATUS_LINKS"]);
    let sem_nada = perfil("CUSTOM", &[]);
    for p in [&tecnico, &recepcao, &sem_nada] {
        assert!(!pode_gerenciar_notas(p), "{}", p.role);
        assert!(!pode_ver_notas(p), "{}", p.role);
    }
    // Personalizado só com Consultar despesas vê, mas não anexa nem apaga.
    let so_despesas = perfil("CUSTOM", &["VIEW_EXPENSES"]);
    assert!(pode_ver_notas(&so_despesas));
    assert!(!pode_gerenciar_notas(&so_despesas));
}

// ─── Validação de arquivos e campos ─────────────────────────────────────────

fn arquivo(nome: &str, bytes: &[u8]) -> ArquivoNotaInput {
    ArquivoNotaInput {
        nome: nome.into(),
        conteudo_base64: b64(bytes),
    }
}

#[test]
fn arquivo_vale_pelo_conteudo_e_a_extensao_precisa_concordar() {
    let pdf = validar_arquivo(&arquivo("C:\\Notas\\NF 123.PDF", PDF)).unwrap();
    assert_eq!((pdf.tipo, pdf.mime, pdf.nome_original.as_str()), ("PDF", MIME_PDF, "NF 123.PDF"));
    let xml = validar_arquivo(&arquivo("nf.xml", NFE_400)).unwrap();
    assert_eq!((xml.tipo, xml.mime), ("XML", MIME_XML));
    let com_bom = [&[0xEF, 0xBB, 0xBF][..], b"\n<nota/>"].concat();
    assert_eq!(validar_arquivo(&arquivo("a.xml", &com_bom)).unwrap().tipo, "XML");

    assert!(validar_arquivo(&arquivo("nf.xml", PDF)).is_err());
    assert!(validar_arquivo(&arquivo("nf.pdf", NFE_400)).is_err());
    assert!(validar_arquivo(&arquivo("foto.jpg", &[0xFF, 0xD8, 0xFF])).is_err());
    assert!(validar_arquivo(&arquivo("vazio.pdf", b"")).is_err());
    assert!(validar_arquivo(&ArquivoNotaInput {
        nome: "x.pdf".into(),
        conteudo_base64: "@@@".into()
    })
    .is_err());
    let grande = [PDF, &vec![0u8; MAX_BYTES_ARQUIVO]].concat();
    assert!(validar_arquivo(&arquivo("grande.pdf", &grande)).unwrap_err().contains("10 MB"));
}

#[test]
fn nota_tem_no_maximo_um_pdf_e_um_xml() {
    assert!(validar_arquivos(&[]).is_err());
    assert_eq!(
        validar_arquivos(&[arquivo("a.pdf", PDF), arquivo("a.xml", NFE_400)])
            .unwrap()
            .len(),
        2
    );
    assert!(validar_arquivos(&[arquivo("a.pdf", PDF), arquivo("b.pdf", PDF)]).is_err());
    assert!(validar_arquivos(&[
        arquivo("a.pdf", PDF),
        arquivo("a.xml", NFE_400),
        arquivo("c.xml", NFE_400)
    ])
    .is_err());
}

fn entrada_valida() -> NovaNotaFiscalInput {
    NovaNotaFiscalInput {
        tipo_documento: Some("NFE".into()),
        numero: Some(" 12345 ".into()),
        serie: Some("1".into()),
        chave_acesso: Some("3524 1111 2223 3300 0181 5500 1000 0123 4511 2345 6784".into()),
        valor_total: Some(467.4),
        data_emissao: Some("2024-11-18".into()),
        emitente_nome: Some("Fornecedor".into()),
        emitente_documento: Some("11.222.333/0001-81".into()),
        ..Default::default()
    }
}

#[test]
fn campos_da_nota_sao_validados_no_backend() {
    let nota = validar_nota(&entrada_valida()).unwrap();
    assert_eq!(nota.numero, "12345");
    assert_eq!(nota.chave_acesso.as_deref(), Some(CHAVE));
    assert_eq!(nota.emitente_documento.as_deref(), Some("11222333000181"));

    let casos: Vec<(&str, NovaNotaFiscalInput)> = vec![
        ("número", NovaNotaFiscalInput { numero: Some("  ".into()), ..entrada_valida() }),
        ("chave", NovaNotaFiscalInput { chave_acesso: Some(format!("{}5", &CHAVE[..43])), ..entrada_valida() }),
        ("valor", NovaNotaFiscalInput { valor_total: Some(-1.0), ..entrada_valida() }),
        ("valor nan", NovaNotaFiscalInput { valor_total: Some(f64::NAN), ..entrada_valida() }),
        ("data", NovaNotaFiscalInput { data_emissao: Some("18/11/2024".into()), ..entrada_valida() }),
        ("documento", NovaNotaFiscalInput { emitente_documento: Some("123".into()), ..entrada_valida() }),
        ("tipo", NovaNotaFiscalInput { tipo_documento: Some("BOLETO".into()), ..entrada_valida() }),
    ];
    for (caso, entrada) in casos {
        assert!(validar_nota(&entrada).is_err(), "{caso}");
    }
}

// ─── Armazenamento em memória ───────────────────────────────────────────────

#[tokio::test]
async fn armazenamento_em_memoria_grava_le_e_apaga() {
    let memoria = ArmazenamentoEmMemoria::default();
    let caminho = caminho_novo(3, &pasta_nova(), MIME_PDF);
    assert!(caminho_valido(&caminho, 3));
    assert!(!caminho_valido(&caminho, 4));
    memoria.gravar(&caminho, MIME_PDF, PDF.to_vec()).await.unwrap();
    assert_eq!(memoria.ler(&caminho).await.unwrap(), PDF);
    memoria.apagar(std::slice::from_ref(&caminho)).await.unwrap();
    assert!(memoria.ler(&caminho).await.is_err());
}

#[test]
fn caminhos_ficam_na_pasta_da_empresa() {
    let pasta = pasta_nova();
    let xml = caminho_novo(7, &pasta, MIME_XML);
    assert!(xml.starts_with(&format!("notas-fiscais/7/{pasta}/")) && xml.ends_with(".xml"));
    assert!(caminho_valido(&xml, 7));
    for invalido in [
        format!("notas-fiscais/8/{pasta}/{}.pdf", pasta),
        format!("notas-fiscais/7/{pasta}/../x.pdf"),
        format!("notas-fiscais/7/{pasta}/{}.exe", pasta),
        format!("notas-fiscais/7/{}/{}.pdf", pasta.to_uppercase(), pasta),
        format!("equipamento-imagens/7/{pasta}/{pasta}.pdf"),
        "notas-fiscais/7/a/b.pdf".to_string(),
    ] {
        assert!(!caminho_valido(&invalido, 7), "{invalido}");
    }
}

#[tokio::test]
async fn falha_do_provedor_nao_grava_nada_no_banco() {
    let memoria = ArmazenamentoEmMemoria::default();
    memoria.falhar.store(true, Ordering::SeqCst);
    let nota = validar_nota(&entrada_valida()).unwrap();
    let arquivos = validar_arquivos(&[arquivo("nf.pdf", PDF)]).unwrap();
    // Banco inalcançável: se o código tentasse gravar a nota, o erro seria do banco.
    let erro = anexar_com(&memoria, &pool_sem_banco(), 1, None, &nota, arquivos)
        .await
        .unwrap_err();
    assert!(erro.contains("Nada foi salvo"), "{erro}");
    assert!(memoria.caminhos().is_empty());
}

#[tokio::test]
async fn falha_no_segundo_arquivo_apaga_o_primeiro() {
    let memoria = ArmazenamentoEmMemoria::default();
    memoria.falhar_na_gravacao.store(2, Ordering::SeqCst);
    let nota = validar_nota(&entrada_valida()).unwrap();
    let arquivos = validar_arquivos(&[arquivo("nf.pdf", PDF), arquivo("nf.xml", NFE_400)]).unwrap();
    let erro = anexar_com(&memoria, &pool_sem_banco(), 1, None, &nota, arquivos)
        .await
        .unwrap_err();
    assert!(erro.contains("nf.xml"), "{erro}");
    assert!(memoria.caminhos().is_empty(), "o PDF já enviado precisa sair do provedor");
}

#[tokio::test]
async fn falha_do_banco_depois_do_envio_apaga_os_arquivos() {
    let memoria = ArmazenamentoEmMemoria::default();
    let nota = validar_nota(&entrada_valida()).unwrap();
    let arquivos = validar_arquivos(&[arquivo("nf.pdf", PDF), arquivo("nf.xml", NFE_400)]).unwrap();
    let erro = anexar_com(&memoria, &pool_sem_banco(), 1, None, &nota, arquivos)
        .await
        .unwrap_err();
    assert!(erro.starts_with("Não foi possível salvar a nota"), "{erro}");
    assert!(memoria.caminhos().is_empty());
}

// ─── Com banco real ─────────────────────────────────────────────────────────
// Rodam só com AUTOOS_NOTAS_TEST_DATABASE_URL apontando para um banco descartável com as
// migrations aplicadas (ex.: o `test_autoos` do ci_migrate). Cobrem empresa alheia, a nota
// completa com o armazenamento em memória e as funções de tíquete da 0076.

async fn banco_de_teste() -> Option<(PgPool, i32, i32, i32)> {
    let url = std::env::var("AUTOOS_NOTAS_TEST_DATABASE_URL").ok()?;
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .unwrap();
    let empresa_id: i32 = sqlx::query_scalar(
        "INSERT INTO empresas (nome, email, status) VALUES ('Notas teste', $1, 'ativo') RETURNING id",
    )
    .bind(format!("notas-{}@teste.invalid", uuid::Uuid::new_v4().simple()))
    .fetch_one(&pool)
    .await
    .unwrap();
    let cliente_id: i32 = sqlx::query_scalar(
        "INSERT INTO clientes (nome, telefone, empresa_id) VALUES ('Cliente Notas', '71999990000', $1)
         RETURNING id",
    )
    .bind(empresa_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let equipamento_id: i32 = sqlx::query_scalar(
        "INSERT INTO equipamentos (serial_number, marca, modelo, tipo, status, defeito_relatado,
             data_entrada, cliente_nome, cliente_id, empresa_id)
         VALUES ('NF-TESTE', 'Zebra', 'ZT230', 'IMPRESSORA', 'RECEBIDO', 'teste', CURRENT_DATE,
             'Cliente Notas', $1, $2)
         RETURNING id",
    )
    .bind(cliente_id)
    .bind(empresa_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    Some((pool, empresa_id, cliente_id, equipamento_id))
}

async fn outra_empresa(pool: &PgPool) -> i32 {
    sqlx::query_scalar(
        "INSERT INTO empresas (nome, email, status) VALUES ('Notas alheia', $1, 'ativo') RETURNING id",
    )
    .bind(format!("notas-alheia-{}@teste.invalid", uuid::Uuid::new_v4().simple()))
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn limpar(pool: &PgPool, empresas: &[i32]) {
    for empresa in empresas {
        for sql in [
            "DELETE FROM notas_fiscais WHERE empresa_id = $1",
            "DELETE FROM equipamentos WHERE empresa_id = $1",
            "DELETE FROM clientes WHERE empresa_id = $1",
        ] {
            sqlx::query(sql).bind(empresa).execute(pool).await.unwrap();
        }
        sqlx::query("DELETE FROM empresas WHERE id = $1")
            .bind(empresa)
            .execute(pool)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn nota_completa_vincula_a_os_e_o_cliente_e_apaga_tudo() {
    let Some((pool, empresa_id, cliente_id, equipamento_id)) = banco_de_teste().await else {
        return;
    };
    let memoria = ArmazenamentoEmMemoria::default();
    let mut nota = validar_nota(&NovaNotaFiscalInput {
        equipamento_id: Some(equipamento_id),
        ..entrada_valida()
    })
    .unwrap();
    resolver_vinculos(&pool, empresa_id, &mut nota).await.unwrap();
    assert_eq!(nota.cliente_id, Some(cliente_id), "OS sem cliente informado leva o cliente da OS");
    let arquivos = validar_arquivos(&[arquivo("nf.pdf", PDF), arquivo("nf.xml", NFE_400)]).unwrap();
    let id = anexar_com(&memoria, &pool, empresa_id, None, &nota, arquivos).await.unwrap();
    assert_eq!(memoria.caminhos().len(), 2);

    let pagina = listar_com(
        &pool,
        empresa_id,
        &FiltroNotasFiscais { equipamento_id: Some(equipamento_id), ..Default::default() },
    )
    .await
    .unwrap();
    assert_eq!(pagina.total, 1);
    let lida = &pagina.itens[0];
    assert_eq!(lida.valor_total, Some(467.4));
    assert_eq!(lida.cliente_nome.as_deref(), Some("Cliente Notas"));
    assert_eq!(
        lida.arquivos.0.iter().map(|a| a.tipo.as_str()).collect::<Vec<_>>(),
        ["PDF", "XML"]
    );
    for busca in ["12345", "fornec", &CHAVE[10..20], &format!("OS {equipamento_id}")] {
        let achou = listar_com(
            &pool,
            empresa_id,
            &FiltroNotasFiscais { busca: Some(busca.into()), ..Default::default() },
        )
        .await
        .unwrap();
        assert_eq!(achou.total, 1, "{busca}");
    }

    // Banco guarda só caminho e metadados; os bytes estão no provedor.
    let (nome, _, bytes) = ler_arquivo_com(&memoria, &pool, empresa_id, lida.arquivos.0[0].id)
        .await
        .unwrap();
    assert_eq!((nome.as_str(), bytes.as_slice()), ("nf.pdf", PDF));
    let colunas_texto: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM notas_fiscais_arquivos WHERE nota_fiscal_id = $1
           AND storage_path LIKE 'notas-fiscais/%' AND length(storage_path) < 120",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(colunas_texto, 2);

    // A mesma chave não entra de novo (antes de enviar qualquer arquivo).
    let mut repetida = validar_nota(&entrada_valida()).unwrap();
    assert!(resolver_vinculos(&pool, empresa_id, &mut repetida)
        .await
        .unwrap_err()
        .contains("já está anexada"));

    let excluida = excluir_com(&memoria, &pool, empresa_id, id).await.unwrap();
    assert_eq!(excluida.caminhos.len(), 2);
    assert!(memoria.caminhos().is_empty());
    let restantes: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM notas_fiscais_arquivos WHERE nota_fiscal_id = $1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(restantes, 0);
    limpar(&pool, &[empresa_id]).await;
}

#[tokio::test]
async fn empresa_alheia_nao_le_nao_vincula_nem_apaga() {
    let Some((pool, empresa_id, cliente_id, equipamento_id)) = banco_de_teste().await else {
        return;
    };
    let alheia = outra_empresa(&pool).await;
    let memoria = ArmazenamentoEmMemoria::default();

    // Vincular OS ou cliente de outra empresa é recusado.
    for entrada in [
        NovaNotaFiscalInput { equipamento_id: Some(equipamento_id), ..entrada_valida() },
        NovaNotaFiscalInput { cliente_id: Some(cliente_id), ..entrada_valida() },
    ] {
        let mut nota = validar_nota(&entrada).unwrap();
        assert!(resolver_vinculos(&pool, alheia, &mut nota).await.is_err());
    }
    // A FK composta também recusa, mesmo se o código pulasse a conferência.
    let mut nota = validar_nota(&entrada_valida()).unwrap();
    nota.equipamento_id = Some(equipamento_id);
    let erro = anexar_com(
        &memoria,
        &pool,
        alheia,
        None,
        &nota,
        validar_arquivos(&[arquivo("nf.pdf", PDF)]).unwrap(),
    )
    .await
    .unwrap_err();
    assert!(erro.contains("não pertence"), "{erro}");
    assert!(memoria.caminhos().is_empty());

    let nota = validar_nota(&entrada_valida()).unwrap();
    let id = anexar_com(
        &memoria,
        &pool,
        empresa_id,
        None,
        &nota,
        validar_arquivos(&[arquivo("nf.pdf", PDF)]).unwrap(),
    )
    .await
    .unwrap();
    let arquivo_id: i32 =
        sqlx::query_scalar("SELECT id FROM notas_fiscais_arquivos WHERE nota_fiscal_id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();

    assert_eq!(
        listar_com(&pool, alheia, &FiltroNotasFiscais::default())
            .await
            .unwrap()
            .total,
        0
    );
    assert!(ler_arquivo_com(&memoria, &pool, alheia, arquivo_id).await.is_err());
    assert!(excluir_com(&memoria, &pool, alheia, id).await.is_err());
    assert_eq!(memoria.caminhos().len(), 1, "a outra empresa não apagou o arquivo");

    // Tíquete: o banco recusa caminho de outra empresa e caminho que não existe para LER.
    let caminho: String =
        sqlx::query_scalar("SELECT storage_path FROM notas_fiscais_arquivos WHERE id = $1")
            .bind(arquivo_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let emitir = |empresa: i32, operacao: &'static str, caminho: String| {
        let pool = pool.clone();
        async move {
            sqlx::query("SELECT public.autoos_notas_emitir_tiquete($1, $2, $3, $4)")
                .bind(hash_hex(uuid::Uuid::new_v4().as_bytes()))
                .bind(empresa)
                .bind(operacao)
                .bind(vec![caminho])
                .execute(&pool)
                .await
        }
    };
    assert!(emitir(alheia, "LER", caminho.clone()).await.is_err());
    assert!(emitir(alheia, "APAGAR", caminho.clone()).await.is_err());
    assert!(emitir(empresa_id, "GRAVAR", caminho.clone()).await.is_err(), "caminho em uso");
    assert!(emitir(empresa_id, "LER", caminho.clone()).await.is_ok());

    limpar(&pool, &[empresa_id, alheia]).await;
}

#[tokio::test]
async fn tiquete_e_de_uso_unico_e_apagar_so_libera_caminho_sem_dono() {
    let Some((pool, empresa_id, _, _)) = banco_de_teste().await else {
        return;
    };
    let memoria = ArmazenamentoEmMemoria::default();
    let nota = validar_nota(&entrada_valida()).unwrap();
    let id = anexar_com(
        &memoria,
        &pool,
        empresa_id,
        None,
        &nota,
        validar_arquivos(&[arquivo("nf.pdf", PDF)]).unwrap(),
    )
    .await
    .unwrap();
    let em_uso: String = sqlx::query_scalar(
        "SELECT storage_path FROM notas_fiscais_arquivos WHERE nota_fiscal_id = $1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let livre = caminho_novo(empresa_id, &pasta_nova(), MIME_XML);

    let tiquete = uuid::Uuid::new_v4().simple().to_string();
    sqlx::query("SELECT public.autoos_notas_emitir_tiquete($1, $2, 'APAGAR', $3)")
        .bind(hash_hex(tiquete.as_bytes()))
        .bind(empresa_id)
        .bind(vec![em_uso.clone(), livre.clone()])
        .execute(&pool)
        .await
        .unwrap();
    let usar = || async {
        sqlx::query_scalar::<_, String>(
            "SELECT caminho FROM public.autoos_notas_usar_tiquete($1, 'APAGAR')",
        )
        .bind(hash_hex(tiquete.as_bytes()))
        .fetch_all(&pool)
        .await
        .unwrap()
    };
    assert_eq!(usar().await, vec![livre], "só o caminho que o banco não usa");
    assert!(usar().await.is_empty(), "uso único");
    limpar(&pool, &[empresa_id]).await;
}
