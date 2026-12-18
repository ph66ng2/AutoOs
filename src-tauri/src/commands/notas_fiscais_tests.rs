use super::*;
use crate::commands::notas_fiscais_storage::ArmazenamentoEmMemoria;
use crate::commands::notas_fiscais_xml::{chave_nfse_valida, numero_da_chave_nfse, valor_normalizado};
use sqlx::postgres::PgPoolOptions;
use std::sync::atomic::Ordering;

const NFE_400: &[u8] = include_bytes!("../../tests/fixtures/notas_fiscais/nfe_400_proc.xml");
const NFE_ANTIGA: &[u8] = include_bytes!("../../tests/fixtures/notas_fiscais/nfe_310_dEmi.xml");
const NFSE: &[u8] = include_bytes!("../../tests/fixtures/notas_fiscais/nfse_nacional.xml");
const NFCE: &[u8] = include_bytes!("../../tests/fixtures/notas_fiscais/nfce_400_proc.xml");
const CHAVE_NFCE: &str = "29241211222333000181650020000043211876543217";
/// NFS-e real do Padrão Nacional (Salvador, 1.02, Emissor Nacional), anonimizada.
const NFSE_REAL: &[u8] = include_bytes!("../../tests/fixtures/notas_fiscais/nfse_nacional_real_2026.xml");
const CHAVE_NFSE: &str = "292740822112223330001810000000000049261270000IXON8";
/// NF-e real de dez/2026 (layout da reforma, com assinatura), anonimizada.
const NFE_REAL_2026: &[u8] = include_bytes!("../../tests/fixtures/notas_fiscais/nfe_400_real_2026.xml");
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
fn nfe_real_de_2026_anonimizada_preenche_todos_os_campos() {
    // XML emitido de verdade: linha única, Signature com outro namespace, autXML, cobr/fat e pag
    // com valores zerados (o valor da nota é o vNF do ICMSTot, não vLiq nem vPag).
    let chave = "29261211222333000181550010000002661233634670";
    assert!(chave_acesso_valida(chave));
    assert_eq!(
        ler_xml_nota(NFE_REAL_2026).unwrap(),
        DadosXmlNota {
            tipo_documento: "NFE".into(),
            numero: Some("266".into()),
            serie: Some("1".into()),
            chave_acesso: Some(chave.into()),
            valor_total: Some("234.00".into()),
            data_emissao: Some("2026-12-16".into()),
            emitente_nome: Some("EMITENTE EXEMPLO TECNOLOGIA LTDA".into()),
            emitente_documento: Some("11222333000181".into()),
            avisos: vec![],
        }
    );
}

#[test]
fn nfse_real_de_salvador_padrao_nacional_preenche_todos_os_campos() {
    // Salvador emite no Padrão Nacional (ADN): raiz NFSe 1.02, chave de 50 posições no Id da
    // infNFSe, com letras no fim. Prestador e tomador anonimizados; valores e estrutura reais.
    assert_eq!(
        ler_xml_nota(NFSE_REAL).unwrap(),
        DadosXmlNota {
            tipo_documento: "NFSE".into(),
            numero: Some("49".into()),
            serie: Some("70000".into()),
            chave_acesso: Some(CHAVE_NFSE.into()),
            valor_total: Some("120.00".into()),
            data_emissao: Some("2026-12-16".into()),
            emitente_nome: Some("PRESTADOR EXEMPLO DE ASSISTENCIA TECNICA EM PERIFERICOS LTDA".into()),
            emitente_documento: Some("11222333000181".into()),
            avisos: vec![],
        }
    );
}

#[test]
fn chave_da_nfse_e_conferida_pela_estrutura_do_padrao_nacional() {
    assert!(chave_nfse_valida(CHAVE_NFSE));
    assert_eq!(numero_da_chave_nfse(CHAVE_NFSE).as_deref(), Some("49"));
    // CNPJ alfanumérico (2026) cabe na posição da inscrição.
    assert!(chave_nfse_valida(&CHAVE_NFSE.replace("11222333000181", "12ABC34501DE35")));
    for invalida in [
        &CHAVE_NFSE[..49],
        &format!("{CHAVE_NFSE}0"),
        &CHAVE_NFSE.to_lowercase(),
        &CHAVE_NFSE.replacen("2927408", "29274A8", 1),
        &CHAVE_NFSE.replace("0000000000049", "00000000000X9"),
        &CHAVE_NFSE.replace("IXON8", "IXON-"),
    ] {
        assert!(!chave_nfse_valida(invalida), "{invalida}");
    }
}

#[test]
fn nfse_com_chave_estranha_ou_numero_divergente_avisa() {
    let texto = String::from_utf8(NFSE_REAL.to_vec()).unwrap();
    let curta = texto.replace(CHAVE_NFSE, &CHAVE_NFSE[..40]);
    let dados = ler_xml_nota(curta.as_bytes()).unwrap();
    assert_eq!(dados.chave_acesso, None);
    assert!(dados.avisos[0].contains("Padrão Nacional"), "{:?}", dados.avisos);
    assert_eq!(dados.numero.as_deref(), Some("49"), "o resto continua preenchido");

    let outro_numero = texto.replace("<nNFSe>49</nNFSe>", "<nNFSe>50</nNFSe>");
    let dados = ler_xml_nota(outro_numero.as_bytes()).unwrap();
    assert_eq!(dados.chave_acesso.as_deref(), Some(CHAVE_NFSE));
    assert!(dados.avisos.iter().any(|a| a.contains("não confere")), "{:?}", dados.avisos);
}

#[test]
fn nfce_modelo_65_preenche_os_mesmos_campos_da_nfe() {
    let dados = ler_xml_nota(NFCE).unwrap();
    assert_eq!(
        dados,
        DadosXmlNota {
            tipo_documento: "NFCE".into(),
            numero: Some("4321".into()),
            serie: Some("2".into()),
            chave_acesso: Some(CHAVE_NFCE.into()),
            valor_total: Some("89.70".into()),
            data_emissao: Some("2024-12-05".into()),
            emitente_nome: Some("MERCADO EXEMPLO DE SUPRIMENTOS LTDA".into()),
            emitente_documento: Some("11222333000181".into()),
            avisos: vec![],
        }
    );
    assert!(chave_acesso_valida(CHAVE_NFCE));
}

#[test]
fn nfce_com_chave_de_dv_errado_perde_so_a_chave() {
    let errada = format!("{}0", &CHAVE_NFCE[..43]);
    assert!(!chave_acesso_valida(&errada));
    let xml = String::from_utf8(NFCE.to_vec()).unwrap().replace(CHAVE_NFCE, &errada);
    let dados = ler_xml_nota(xml.as_bytes()).unwrap();
    assert_eq!(dados.tipo_documento, "NFCE", "o tipo vem de ide/mod");
    assert_eq!(dados.chave_acesso, None);
    assert!(dados.avisos[0].contains("dígito verificador"), "{:?}", dados.avisos);
    assert_eq!(dados.numero.as_deref(), Some("4321"));
}

#[test]
fn tipo_da_nota_sai_do_modelo_ou_da_chave() {
    // A NF-e de exemplo é modelo 55.
    assert_eq!(ler_xml_nota(NFE_400).unwrap().tipo_documento, "NFE");
    // Sem ide/mod, o modelo da chave decide.
    let sem_mod = String::from_utf8(NFCE.to_vec()).unwrap().replace("<mod>65</mod>", "");
    assert_eq!(ler_xml_nota(sem_mod.as_bytes()).unwrap().tipo_documento, "NFCE");
    // ide/mod e chave discordando: vale o ide/mod e a tela avisa.
    let discorda = String::from_utf8(NFCE.to_vec()).unwrap().replace("<mod>65</mod>", "<mod>55</mod>");
    let dados = ler_xml_nota(discorda.as_bytes()).unwrap();
    assert_eq!(dados.tipo_documento, "NFE");
    assert!(dados.avisos.iter().any(|a| a.contains("não confere")), "{:?}", dados.avisos);
    // Modelo desconhecido: fica NF-e, com aviso.
    let estranho = String::from_utf8(NFE_400.to_vec()).unwrap().replace("<mod>55</mod>", "<mod>57</mod>");
    let dados = ler_xml_nota(estranho.as_bytes()).unwrap();
    assert_eq!(dados.tipo_documento, "NFE");
    assert!(!dados.avisos.is_empty());
}

#[test]
fn modelo_da_chave_esta_nas_posicoes_21_e_22() {
    assert_eq!(modelo_da_chave(CHAVE), Some("55"));
    assert_eq!(modelo_da_chave(CHAVE_NFCE), Some("65"));
    assert_eq!(modelo_da_chave("123"), None);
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

#[test]
fn toda_mutacao_de_nota_exige_gerencia_no_backend() {
    // Anexar, editar, acrescentar/trocar arquivo, apagar e ler XML para preencher passam por
    // `exigir_gerencia` (VIEW_EXPENSES + FINANCIAL_ACTIONS); listar, abrir e baixar só por
    // VIEW_EXPENSES. Trava a regra no código-fonte dos comandos.
    let fonte = include_str!("notas_fiscais.rs");
    let corpo = |comando: &str| -> String {
        let inicio = fonte
            .find(&format!("pub async fn {comando}("))
            .unwrap_or_else(|| panic!("comando {comando} não encontrado"));
        let resto = &fonte[inicio..];
        let fim = resto[1..].find("\n#[tauri::command]").map_or(resto.len(), |i| i + 1);
        resto[..fim].to_string()
    };
    for comando in [
        "anexar_nota_fiscal",
        "editar_nota_fiscal",
        "acrescentar_arquivo_nota_fiscal",
        "excluir_nota_fiscal",
        "ler_xml_nota_fiscal",
    ] {
        let corpo = corpo(comando);
        let primeira = corpo.lines().nth(2).unwrap_or_default();
        assert!(
            corpo.lines().take(4).any(|l| l.contains("exigir_gerencia().await?")),
            "{comando} precisa começar por exigir_gerencia: {primeira}"
        );
    }
    for comando in ["listar_notas_fiscais", "abrir_arquivo_nota_fiscal", "baixar_arquivo_nota_fiscal"] {
        assert!(corpo(comando).contains("PERMISSION_VIEW_EXPENSES"), "{comando}");
    }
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

#[test]
fn nfce_e_aceita_e_o_modelo_da_chave_precisa_bater_com_o_tipo() {
    let nfce = validar_nota(&NovaNotaFiscalInput {
        tipo_documento: Some("nfce".into()),
        chave_acesso: Some(CHAVE_NFCE.into()),
        ..entrada_valida()
    })
    .unwrap();
    assert_eq!(nfce.tipo_documento, "NFCE");
    let erro = validar_nota(&NovaNotaFiscalInput {
        chave_acesso: Some(CHAVE_NFCE.into()),
        ..entrada_valida()
    })
    .unwrap_err();
    assert!(erro.contains("NFC-e"), "{erro}");
    assert!(validar_nota(&NovaNotaFiscalInput {
        tipo_documento: Some("NFCE".into()),
        ..entrada_valida()
    })
    .is_err());
    // Tipo "Outro" aceita qualquer chave válida.
    assert!(validar_nota(&NovaNotaFiscalInput {
        tipo_documento: Some("OUTRO".into()),
        chave_acesso: Some(CHAVE_NFCE.into()),
        ..entrada_valida()
    })
    .is_ok());
}

#[test]
fn nfse_aceita_a_chave_de_50_posicoes_e_as_outras_nao() {
    let nfse = validar_nota(&NovaNotaFiscalInput {
        tipo_documento: Some("NFSE".into()),
        numero: Some("49".into()),
        chave_acesso: Some(" 2927 4082 2112 2233 3000 1810 0000 0000 0049 2612 7000 0ixo n8 ".into()),
        ..entrada_valida()
    })
    .unwrap();
    assert_eq!(nfse.chave_acesso.as_deref(), Some(CHAVE_NFSE), "maiúsculas, sem espaços");
    let erro = validar_nota(&NovaNotaFiscalInput {
        tipo_documento: Some("NFSE".into()),
        chave_acesso: Some(CHAVE_NFSE[..45].into()),
        ..entrada_valida()
    })
    .unwrap_err();
    assert!(erro.contains("50 posições"), "{erro}");
    // NF-e com chave de NFS-e: as letras saem e sobra uma chave inválida.
    assert!(validar_nota(&NovaNotaFiscalInput {
        chave_acesso: Some(CHAVE_NFSE.into()),
        ..entrada_valida()
    })
    .is_err());
}

// ─── Mescla do XML (puro) ───────────────────────────────────────────────────

fn campos_do(xml: &[u8]) -> CamposNota {
    CamposNota::do_xml(&ler_xml_nota(xml).unwrap())
}

/// Chave de 44 dígitos com o DV certo para os 43 primeiros.
fn com_dv(base: &str) -> String {
    (0..10)
        .map(|dv| format!("{base}{dv}"))
        .find(|c| chave_acesso_valida(c))
        .unwrap()
}

/// A NF-e de exemplo com outro número, valor e chave (uma "segunda versão" do XML).
fn nfe_trocada() -> (String, String) {
    let chave = com_dv(&format!("{}000012399{}", &CHAVE[..25], &CHAVE[34..43]));
    let xml = String::from_utf8(NFE_400.to_vec())
        .unwrap()
        .replace(CHAVE, &chave)
        .replace("<nNF>12345</nNF>", "<nNF>12399</nNF>")
        .replace("<vNF>467.40</vNF>", "<vNF>500.00</vNF>");
    (xml, chave)
}

#[test]
fn ao_anexar_so_conta_como_do_xml_o_que_ficou_igual_ao_xml() {
    let nota = validar_nota(&entrada_valida()).unwrap();
    let iguais = campos_iguais_ao_xml(&CamposNota::da_nota(&nota), &campos_do(NFE_400));
    // O operador trocou o nome do emitente antes de salvar: esse é "à mão".
    assert_eq!(
        iguais,
        ["numero", "serie", "chave_acesso", "valor_total", "data_emissao", "emitente_documento"]
    );
}

#[test]
fn trocar_o_xml_substitui_os_campos_do_xml_e_mantem_os_editados() {
    let nota = validar_nota(&entrada_valida()).unwrap();
    let atual = CamposNota::da_nota(&nota);
    let do_xml = campos_iguais_ao_xml(&atual, &campos_do(NFE_400));
    let (xml, chave) = nfe_trocada();
    let mescla = mesclar_xml(&atual, &do_xml, &campos_do(xml.as_bytes()));
    assert_eq!(mescla.campos.numero.as_deref(), Some("12399"));
    assert_eq!(mescla.campos.valor_total.as_deref(), Some("500.00"));
    assert_eq!(mescla.campos.chave_acesso.as_deref(), Some(chave.as_str()));
    assert_eq!(mescla.campos.emitente_nome.as_deref(), Some("Fornecedor"), "editado à mão fica");
    assert_eq!(mescla.atualizados, ["numero", "chave_acesso", "valor_total"]);
    assert!(!mescla.campos_do_xml.contains(&"emitente_nome".to_string()));
    assert_eq!(mescla.avisos.len(), 1);
    assert!(mescla.avisos[0].starts_with("Emitente: mantido"), "{:?}", mescla.avisos);
}

#[test]
fn xml_numa_nota_so_com_pdf_preenche_os_vazios_e_avisa_o_que_diverge() {
    let atual = CamposNota {
        tipo_documento: "NFE".into(),
        numero: Some("12345".into()),
        valor_total: Some("460.00".into()),
        ..Default::default()
    };
    let mescla = mesclar_xml(&atual, &[], &campos_do(NFE_400));
    assert_eq!(mescla.campos.valor_total.as_deref(), Some("460.00"), "digitado à mão fica");
    assert_eq!(mescla.campos.chave_acesso.as_deref(), Some(CHAVE));
    assert_eq!(mescla.campos.serie.as_deref(), Some("1"));
    assert_eq!(
        mescla.campos.emitente_nome.as_deref(),
        Some("FORNECEDOR EXEMPLO DE ETIQUETAS LTDA")
    );
    assert!(mescla.campos_do_xml.contains(&"numero".to_string()), "igual ao XML conta como do XML");
    assert!(!mescla.campos_do_xml.contains(&"valor_total".to_string()));
    assert_eq!(mescla.avisos.len(), 1);
    assert!(mescla.avisos[0].contains("Valor total"), "{:?}", mescla.avisos);
}

#[test]
fn o_tipo_segue_o_xml_e_campo_ausente_no_xml_novo_fica() {
    let atual = CamposNota {
        tipo_documento: "NFE".into(),
        numero: Some("1".into()),
        serie: Some("9".into()),
        ..Default::default()
    };
    let sem_serie = String::from_utf8(NFCE.to_vec()).unwrap().replace("<serie>2</serie>", "");
    let mescla = mesclar_xml(&atual, &["numero".into(), "serie".into()], &campos_do(sem_serie.as_bytes()));
    assert_eq!(mescla.campos.tipo_documento, "NFCE");
    assert_eq!(mescla.campos.numero.as_deref(), Some("4321"));
    assert_eq!(mescla.campos.serie.as_deref(), Some("9"), "o XML novo não traz série");
    assert!(!mescla.campos_do_xml.contains(&"serie".to_string()));
    assert_eq!(mescla.atualizados[0], "tipo_documento");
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

fn alvo(ja_tem: bool) -> AlvoArquivo {
    AlvoArquivo {
        nota_id: 1,
        pasta: pasta_nova(),
        ja_tem,
        versao: None,
    }
}

#[tokio::test]
async fn acrescentar_arquivo_que_ja_existe_sem_substituir_e_recusado_antes_de_enviar() {
    let memoria = ArmazenamentoEmMemoria::default();
    let xml = validar_arquivo(&arquivo("nf.xml", NFE_400)).unwrap();
    let erro = acrescentar_arquivo_com(&memoria, &pool_sem_banco(), 1, &alvo(true), xml, false, None)
        .await
        .unwrap_err();
    assert!(erro.contains("Trocar XML"), "{erro}");
    assert!(memoria.caminhos().is_empty());
}

#[tokio::test]
async fn acrescentar_arquivo_com_falha_do_provedor_nao_mexe_no_banco() {
    let memoria = ArmazenamentoEmMemoria::default();
    memoria.falhar.store(true, Ordering::SeqCst);
    let pdf = validar_arquivo(&arquivo("nf.pdf", PDF)).unwrap();
    // Banco inalcançável: se o código tentasse gravar, o erro seria do banco.
    let erro = acrescentar_arquivo_com(&memoria, &pool_sem_banco(), 1, &alvo(false), pdf, false, None)
        .await
        .unwrap_err();
    assert!(erro.contains("Nada foi salvo") && erro.contains("nf.pdf"), "{erro}");
    assert!(memoria.caminhos().is_empty());
}

#[tokio::test]
async fn acrescentar_arquivo_com_falha_do_banco_apaga_o_que_subiu() {
    let memoria = ArmazenamentoEmMemoria::default();
    let xml = validar_arquivo(&arquivo("nf.xml", NFE_400)).unwrap();
    let campos = campos_do(NFE_400);
    let erro = acrescentar_arquivo_com(
        &memoria,
        &pool_sem_banco(),
        1,
        &alvo(true),
        xml,
        true,
        Some(&campos),
    )
    .await
    .unwrap_err();
    assert!(erro.contains("Nada foi salvo"), "{erro}");
    assert!(memoria.caminhos().is_empty(), "o XML enviado precisa sair do provedor");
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

async fn campos_do_xml_salvos(pool: &PgPool, id: i32) -> Vec<String> {
    sqlx::query_scalar("SELECT campos_do_xml FROM notas_fiscais WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn nota_lida(pool: &PgPool, empresa_id: i32, id: i32) -> NotaFiscalRow {
    listar_com(pool, empresa_id, &FiltroNotasFiscais::default())
        .await
        .unwrap()
        .itens
        .into_iter()
        .find(|n| n.id == id)
        .unwrap()
}

#[tokio::test]
async fn nota_so_com_pdf_recebe_o_xml_e_depois_troca_o_xml_sem_perder_o_editado() {
    let Some((pool, empresa_id, _, _)) = banco_de_teste().await else {
        return;
    };
    let memoria = ArmazenamentoEmMemoria::default();
    // Só PDF, digitada à mão: número e valor.
    let nota = validar_nota(&NovaNotaFiscalInput {
        chave_acesso: None,
        serie: None,
        emitente_nome: None,
        emitente_documento: None,
        valor_total: Some(460.0),
        ..entrada_valida()
    })
    .unwrap();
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
    assert!(campos_do_xml_salvos(&pool, id).await.is_empty());

    // Acrescenta o XML: preenche os vazios, mantém o valor digitado e avisa.
    let xml = validar_arquivo(&arquivo("nf.xml", NFE_400)).unwrap();
    let alvo = alvo_do_arquivo(&pool, empresa_id, id, "XML", None).await.unwrap();
    assert!(!alvo.ja_tem);
    let feito = acrescentar_arquivo_com(&memoria, &pool, empresa_id, &alvo, xml, false, Some(&campos_do(NFE_400)))
        .await
        .unwrap();
    assert_eq!(feito.avisos.len(), 1, "{:?}", feito.avisos);
    let lida = nota_lida(&pool, empresa_id, id).await;
    assert_eq!(lida.chave_acesso.as_deref(), Some(CHAVE));
    assert_eq!(lida.valor_total, Some(460.0));
    assert_eq!(lida.arquivos.0.len(), 2);
    assert_eq!(memoria.caminhos().len(), 2);
    // O XML ficou na mesma pasta da nota.
    let pastas: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT split_part(storage_path, '/', 3)) FROM notas_fiscais_arquivos
         WHERE nota_fiscal_id = $1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pastas, 1);

    // Mandar outro XML sem "trocar" é recusado.
    let alvo = alvo_do_arquivo(&pool, empresa_id, id, "XML", None).await.unwrap();
    assert!(alvo.ja_tem);

    // Edita o emitente à mão: ele sai de campos_do_xml.
    let mut editada = validar_nota(&NovaNotaFiscalInput {
        emitente_nome: Some("Fornecedor Editado".into()),
        valor_total: Some(460.0),
        ..entrada_valida()
    })
    .unwrap();
    resolver_vinculos_exceto(&pool, empresa_id, &mut editada, Some(id)).await.unwrap();
    let versao = nota_lida(&pool, empresa_id, id).await.atualizado_em;
    let edicao = editar_com(&pool, empresa_id, id, &editada, versao.as_deref()).await.unwrap();
    assert_eq!(edicao.alterados, ["emitente_nome"]);
    assert!(!campos_do_xml_salvos(&pool, id).await.contains(&"emitente_nome".to_string()));
    // A mesma versão de novo é recusada: a nota mudou depois dela.
    let erro = editar_com(&pool, empresa_id, id, &editada, versao.as_deref()).await.unwrap_err();
    assert!(erro.contains("outro computador"), "{erro}");

    // Troca o XML: número, chave e valor do XML novo? Valor não (digitado), emitente não (editado).
    let antigo: String = sqlx::query_scalar(
        "SELECT storage_path FROM notas_fiscais_arquivos WHERE nota_fiscal_id = $1 AND tipo = 'XML'",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let (novo_xml, nova_chave) = nfe_trocada();
    let arquivo_novo = validar_arquivo(&arquivo("nf-v2.xml", novo_xml.as_bytes())).unwrap();
    let feito = acrescentar_arquivo_com(
        &memoria,
        &pool,
        empresa_id,
        &alvo,
        arquivo_novo,
        true,
        Some(&campos_do(novo_xml.as_bytes())),
    )
    .await
    .unwrap();
    assert_eq!(feito.campos_atualizados, ["numero", "chave_acesso"]);
    let lida = nota_lida(&pool, empresa_id, id).await;
    assert_eq!(lida.numero.as_deref(), Some("12399"));
    assert_eq!(lida.chave_acesso.as_deref(), Some(nova_chave.as_str()));
    assert_eq!(lida.valor_total, Some(460.0));
    assert_eq!(lida.emitente_nome.as_deref(), Some("Fornecedor Editado"));
    assert_eq!(lida.arquivos.0.len(), 2);
    assert!(lida.arquivos.0.iter().any(|a| a.nome_original == "nf-v2.xml"));
    assert!(!memoria.caminhos().contains(&antigo), "o XML antigo sai do armazenamento");
    assert_eq!(memoria.caminhos().len(), 2);
    limpar(&pool, &[empresa_id]).await;
}

#[tokio::test]
async fn editar_troca_vinculos_e_recusa_chave_de_outra_nota_e_empresa_alheia() {
    let Some((pool, empresa_id, cliente_id, equipamento_id)) = banco_de_teste().await else {
        return;
    };
    let alheia = outra_empresa(&pool).await;
    let memoria = ArmazenamentoEmMemoria::default();
    let pdf = || validar_arquivos(&[arquivo("nf.pdf", PDF)]).unwrap();
    let primeira = anexar_com(&memoria, &pool, empresa_id, None, &validar_nota(&entrada_valida()).unwrap(), pdf())
        .await
        .unwrap();
    let segunda_nota = validar_nota(&NovaNotaFiscalInput {
        tipo_documento: Some("NFCE".into()),
        numero: Some("4321".into()),
        chave_acesso: Some(CHAVE_NFCE.into()),
        ..entrada_valida()
    })
    .unwrap();
    let segunda = anexar_com(&memoria, &pool, empresa_id, None, &segunda_nota, pdf()).await.unwrap();
    assert_eq!(nota_lida(&pool, empresa_id, segunda).await.tipo_documento, "NFCE");

    // Vincula a OS (e o cliente vem junto).
    let mut com_os = validar_nota(&NovaNotaFiscalInput {
        equipamento_id: Some(equipamento_id),
        ..entrada_valida()
    })
    .unwrap();
    resolver_vinculos_exceto(&pool, empresa_id, &mut com_os, Some(primeira)).await.unwrap();
    let feita = editar_com(&pool, empresa_id, primeira, &com_os, None).await.unwrap();
    assert_eq!(feita.alterados, ["equipamento_id", "cliente_id"]);
    let lida = nota_lida(&pool, empresa_id, primeira).await;
    assert_eq!((lida.equipamento_id, lida.cliente_id), (Some(equipamento_id), Some(cliente_id)));

    // Sem mudança nada é gravado.
    assert!(editar_com(&pool, empresa_id, primeira, &com_os, None).await.unwrap().alterados.is_empty());

    // A chave da outra nota é recusada (pela conferência e pelo índice).
    let mut repetida = validar_nota(&NovaNotaFiscalInput {
        tipo_documento: Some("NFCE".into()),
        chave_acesso: Some(CHAVE_NFCE.into()),
        ..entrada_valida()
    })
    .unwrap();
    assert!(resolver_vinculos_exceto(&pool, empresa_id, &mut repetida, Some(primeira)).await.is_err());
    let erro = editar_com(&pool, empresa_id, primeira, &repetida, None).await.unwrap_err();
    assert!(erro.contains("já está anexada"), "{erro}");

    // Outra empresa não edita nem acrescenta arquivo.
    assert!(editar_com(&pool, alheia, primeira, &com_os, None).await.is_err());
    assert!(alvo_do_arquivo(&pool, alheia, primeira, "XML", None).await.is_err());
    limpar(&pool, &[empresa_id, alheia]).await;
}

#[tokio::test]
async fn nfse_real_e_gravada_com_a_chave_de_50_posicoes_e_achada_pela_busca() {
    let Some((pool, empresa_id, _, _)) = banco_de_teste().await else {
        return;
    };
    let memoria = ArmazenamentoEmMemoria::default();
    let dados = ler_xml_nota(NFSE_REAL).unwrap();
    let mut nota = validar_nota(&NovaNotaFiscalInput {
        tipo_documento: Some(dados.tipo_documento.clone()),
        numero: dados.numero.clone(),
        serie: dados.serie.clone(),
        chave_acesso: dados.chave_acesso.clone(),
        valor_total: Some(120.0),
        data_emissao: dados.data_emissao.clone(),
        emitente_nome: dados.emitente_nome.clone(),
        emitente_documento: dados.emitente_documento.clone(),
        ..Default::default()
    })
    .unwrap();
    nota.campos_do_xml = campos_iguais_ao_xml(&CamposNota::da_nota(&nota), &CamposNota::do_xml(&dados));
    assert_eq!(nota.campos_do_xml.len(), 7, "{:?}", nota.campos_do_xml);
    let arquivos = validar_arquivos(&[arquivo("nfse.xml", NFSE_REAL)]).unwrap();
    let id = anexar_com(&memoria, &pool, empresa_id, None, &nota, arquivos).await.unwrap();
    let lida = nota_lida(&pool, empresa_id, id).await;
    assert_eq!(lida.chave_acesso.as_deref(), Some(CHAVE_NFSE));
    assert_eq!(lida.serie.as_deref(), Some("70000"));
    let achou = listar_com(
        &pool,
        empresa_id,
        &FiltroNotasFiscais { busca: Some("ixon8".into()), ..Default::default() },
    )
    .await
    .unwrap();
    assert_eq!(achou.total, 1, "busca pela chave sem diferenciar maiúsculas");
    // O banco recusa chave de 50 posições em tipo que não é NFS-e (mesmo pulando a validação).
    let recusada = sqlx::query("UPDATE notas_fiscais SET tipo_documento = 'NFE' WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await;
    assert!(recusada.unwrap_err().to_string().contains("ck_notas_fiscais_chave"));
    limpar(&pool, &[empresa_id]).await;
}

// ─── CNPJ alfanumérico (IN RFB 2.229/2024, NT 2025.001) ─────────────────────

/// Exemplo oficial da Receita: 12.ABC.345/01DE-35.
const CNPJ_ALFA: &str = "12ABC34501DE35";
/// Chave de NF-e de um emitente com o CNPJ acima (posições 7 a 20), DV com ASCII − 48.
const CHAVE_ALFA: &str = "29261212ABC34501DE35550010000002661233634671";

/// A NF-e real de 2026 como se o emitente tivesse CNPJ alfanumérico.
fn nfe_de_cnpj_alfanumerico() -> String {
    let chave_real = "29261211222333000181550010000002661233634670";
    String::from_utf8(NFE_REAL_2026.to_vec())
        .unwrap()
        .replace(chave_real, CHAVE_ALFA)
        .replace("<emit><CNPJ>11222333000181</CNPJ>", &format!("<emit><CNPJ>{CNPJ_ALFA}</CNPJ>"))
}

#[test]
fn cnpj_alfanumerico_e_conferido_pelos_dvs_oficiais() {
    use crate::commands::notas_fiscais_xml::{cnpj_valido, cpf_valido, documento_valido};
    assert!(cnpj_valido(CNPJ_ALFA));
    assert!(cnpj_valido("11222333000181"), "o CNPJ só de números continua valendo");
    assert!(cpf_valido("12345678909"));
    for errado in [
        "12ABC34501DE36",  // DV errado
        "12ABC34501DE3A",  // DV com letra
        "12abc34501de35",  // minúsculas não são guardadas assim
        "12ABC34501DE3",   // curto
        "AAAAAAAAAAAAAA",  // repetido
        "00000000000000",
        "11111111111",
    ] {
        assert!(!documento_valido(errado), "{errado}");
    }
}

#[test]
fn chave_de_acesso_aceita_cnpj_alfanumerico_so_nas_posicoes_do_cnpj() {
    assert!(chave_acesso_valida(CHAVE_ALFA));
    assert!(!chave_acesso_valida(&format!("{}0", &CHAVE_ALFA[..43])), "DV errado");
    // Letra fora do CNPJ (no número da nota) é recusada, mesmo com o DV recalculado.
    let letra_no_numero = format!("{}A{}", &CHAVE_ALFA[..34], &CHAVE_ALFA[35..43]);
    assert!((0..10).all(|dv| !chave_acesso_valida(&format!("{letra_no_numero}{dv}"))));
    assert_eq!(modelo_da_chave(CHAVE_ALFA), Some("55"));
}

#[test]
fn xml_de_emitente_com_cnpj_alfanumerico_preenche_cnpj_e_chave() {
    let dados = ler_xml_nota(nfe_de_cnpj_alfanumerico().as_bytes()).unwrap();
    assert_eq!(dados.emitente_documento.as_deref(), Some(CNPJ_ALFA));
    assert_eq!(dados.chave_acesso.as_deref(), Some(CHAVE_ALFA));
    assert_eq!(dados.tipo_documento, "NFE");
    assert!(dados.avisos.is_empty(), "{:?}", dados.avisos);
    // CNPJ com DV errado no XML: fica vazio, com aviso, e o resto da nota é lido.
    let errado = nfe_de_cnpj_alfanumerico().replace(
        &format!("<emit><CNPJ>{CNPJ_ALFA}</CNPJ>"),
        "<emit><CNPJ>12ABC34501DE99</CNPJ>",
    );
    let dados = ler_xml_nota(errado.as_bytes()).unwrap();
    assert_eq!(dados.emitente_documento, None);
    assert_eq!(dados.numero.as_deref(), Some("266"));
    assert!(dados.avisos.iter().any(|a| a.contains("CNPJ ou CPF do emitente")), "{:?}", dados.avisos);
}

#[test]
fn backend_aceita_cnpj_alfanumerico_digitado_e_recusa_dv_errado() {
    let nota = validar_nota(&NovaNotaFiscalInput {
        chave_acesso: Some("2926 1212ab c345 01de 3555 0010 0000 0266 1233 6346 71".into()),
        emitente_documento: Some("12.abc.345/01de-35".into()),
        ..entrada_valida()
    })
    .unwrap();
    assert_eq!(nota.emitente_documento.as_deref(), Some(CNPJ_ALFA));
    assert_eq!(nota.chave_acesso.as_deref(), Some(CHAVE_ALFA));
    for documento in ["12.ABC.345/01DE-36", "11.222.333/0001-82", "123.456.789-00"] {
        let erro = validar_nota(&NovaNotaFiscalInput {
            emitente_documento: Some(documento.into()),
            ..entrada_valida()
        })
        .unwrap_err();
        assert!(erro.contains("CNPJ ou CPF"), "{documento}: {erro}");
    }
    let cpf = validar_nota(&NovaNotaFiscalInput {
        emitente_documento: Some("123.456.789-09".into()),
        ..entrada_valida()
    })
    .unwrap();
    assert_eq!(cpf.emitente_documento.as_deref(), Some("12345678909"));
}

#[tokio::test]
async fn nota_de_cnpj_alfanumerico_e_gravada_e_achada_pela_busca() {
    let Some((pool, empresa_id, _, _)) = banco_de_teste().await else {
        return;
    };
    let memoria = ArmazenamentoEmMemoria::default();
    let xml = nfe_de_cnpj_alfanumerico();
    let dados = ler_xml_nota(xml.as_bytes()).unwrap();
    let mut nota = validar_nota(&NovaNotaFiscalInput {
        tipo_documento: Some(dados.tipo_documento.clone()),
        numero: dados.numero.clone(),
        serie: dados.serie.clone(),
        chave_acesso: dados.chave_acesso.clone(),
        valor_total: Some(234.0),
        data_emissao: dados.data_emissao.clone(),
        emitente_nome: dados.emitente_nome.clone(),
        emitente_documento: dados.emitente_documento.clone(),
        ..Default::default()
    })
    .unwrap();
    nota.campos_do_xml = campos_iguais_ao_xml(&CamposNota::da_nota(&nota), &CamposNota::do_xml(&dados));
    let arquivos = validar_arquivos(&[arquivo("nfe.xml", xml.as_bytes())]).unwrap();
    let id = anexar_com(&memoria, &pool, empresa_id, None, &nota, arquivos).await.unwrap();
    let lida = nota_lida(&pool, empresa_id, id).await;
    assert_eq!(lida.emitente_documento.as_deref(), Some(CNPJ_ALFA));
    assert_eq!(lida.chave_acesso.as_deref(), Some(CHAVE_ALFA));
    for busca in ["abc34501", "12ab"] {
        let achou = listar_com(
            &pool,
            empresa_id,
            &FiltroNotasFiscais { busca: Some(busca.into()), ..Default::default() },
        )
        .await
        .unwrap();
        assert_eq!(achou.total, 1, "busca {busca}");
    }
    // O banco ainda recusa letra fora das posições do CNPJ e letra minúscula.
    for (sql, valor) in [
        ("UPDATE notas_fiscais SET emitente_documento = $2 WHERE id = $1", "12abc34501de35"),
        ("UPDATE notas_fiscais SET emitente_documento = $2 WHERE id = $1", "12ABC34501DEXX"),
        ("UPDATE notas_fiscais SET chave_acesso = $2 WHERE id = $1", "2926121ABC34501DE35550010000002661233634671A"),
    ] {
        let recusada = sqlx::query(sql).bind(id).bind(valor).execute(&pool).await;
        assert!(recusada.is_err(), "{valor}");
    }
    limpar(&pool, &[empresa_id]).await;
}

// ─── Revisão do PR: troca às cegas e mescla inconsistente ──────────────────

#[tokio::test]
async fn trocar_arquivo_com_versao_velha_nao_apaga_a_troca_do_outro_computador() {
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
    let vista = nota_lida(&pool, empresa_id, id).await.atualizado_em.unwrap();
    // Os dois computadores abrem "Trocar PDF" vendo a mesma versão.
    let alvo_1 = alvo_do_arquivo(&pool, empresa_id, id, "PDF", Some(&vista)).await.unwrap();
    let alvo_2 = alvo_do_arquivo(&pool, empresa_id, id, "PDF", Some(&vista)).await.unwrap();
    let pdf_1 = validar_arquivo(&arquivo("troca-1.pdf", PDF)).unwrap();
    acrescentar_arquivo_com(&memoria, &pool, empresa_id, &alvo_1, pdf_1, true, None)
        .await
        .unwrap();
    // O segundo chega depois: recusado, e a troca do primeiro fica (no banco e no armazenamento).
    let pdf_2 = validar_arquivo(&arquivo("troca-2.pdf", PDF)).unwrap();
    let erro = acrescentar_arquivo_com(&memoria, &pool, empresa_id, &alvo_2, pdf_2, true, None)
        .await
        .unwrap_err();
    assert!(erro.contains("outro computador"), "{erro}");
    let lida = nota_lida(&pool, empresa_id, id).await;
    assert_eq!(lida.arquivos.0.len(), 1);
    assert_eq!(lida.arquivos.0[0].nome_original, "troca-1.pdf");
    assert_eq!(memoria.caminhos().len(), 1, "o envio recusado sai do armazenamento");
    // Pedido novo com a versão velha nem sobe o arquivo.
    let erro = alvo_do_arquivo(&pool, empresa_id, id, "PDF", Some(&vista)).await.unwrap_err();
    assert!(erro.contains("outro computador"), "{erro}");
    // Com a versão atual, passa.
    let atual = lida.atualizado_em.unwrap();
    assert!(alvo_do_arquivo(&pool, empresa_id, id, "PDF", Some(&atual)).await.is_ok());
    limpar(&pool, &[empresa_id]).await;
}

#[tokio::test]
async fn xml_que_deixaria_a_nota_inconsistente_e_recusado_sem_gravar() {
    let Some((pool, empresa_id, _, _)) = banco_de_teste().await else {
        return;
    };
    let memoria = ArmazenamentoEmMemoria::default();
    // NF-e digitada à mão com chave de modelo 55; chega o XML de uma NFC-e (modelo 65).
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
    let alvo = alvo_do_arquivo(&pool, empresa_id, id, "XML", None).await.unwrap();
    let xml = validar_arquivo(&arquivo("nfce.xml", NFCE)).unwrap();
    let erro = acrescentar_arquivo_com(&memoria, &pool, empresa_id, &alvo, xml, false, Some(&campos_do(NFCE)))
        .await
        .unwrap_err();
    assert!(erro.contains("inconsistente") && erro.contains("Editar nota"), "{erro}");
    let lida = nota_lida(&pool, empresa_id, id).await;
    assert_eq!(lida.tipo_documento, "NFE");
    assert_eq!(lida.chave_acesso.as_deref(), Some(CHAVE));
    assert_eq!(lida.arquivos.0.len(), 1, "o XML não entrou");
    assert_eq!(memoria.caminhos().len(), 1, "o XML enviado sai do armazenamento");
    // Apagando a chave pela edição, o mesmo XML entra e preenche a chave da NFC-e.
    let sem_chave = validar_nota(&NovaNotaFiscalInput { chave_acesso: None, ..entrada_valida() }).unwrap();
    let versao = lida.atualizado_em;
    editar_com(&pool, empresa_id, id, &sem_chave, versao.as_deref()).await.unwrap();
    let xml = validar_arquivo(&arquivo("nfce.xml", NFCE)).unwrap();
    acrescentar_arquivo_com(&memoria, &pool, empresa_id, &alvo, xml, false, Some(&campos_do(NFCE)))
        .await
        .unwrap();
    let lida = nota_lida(&pool, empresa_id, id).await;
    assert_eq!(lida.tipo_documento, "NFCE");
    assert_eq!(lida.chave_acesso.as_deref(), Some(CHAVE_NFCE));
    limpar(&pool, &[empresa_id]).await;
}

#[test]
fn mescla_e_conferida_como_a_edicao() {
    let salva = |chave: Option<&str>| NotaSalva {
        tipo_documento: "NFE".into(),
        numero: Some("1".into()),
        serie: None,
        chave_acesso: chave.map(str::to_string),
        valor_total: Some("10.00".into()),
        data_emissao: None,
        emitente_nome: None,
        emitente_documento: None,
        equipamento_id: None,
        cliente_id: None,
        observacao: None,
        campos_do_xml: Vec::new(),
        versao: String::new(),
    };
    let com_chave_manual = salva(Some(CHAVE));
    let mescla = mesclar_xml(&com_chave_manual.campos(), &[], &campos_do(NFCE));
    assert_eq!(mescla.campos.tipo_documento, "NFCE");
    assert!(conferir_mescla(&com_chave_manual, &mescla.campos).is_err());
    let sem_chave = salva(None);
    let mescla = mesclar_xml(&sem_chave.campos(), &[], &campos_do(NFCE));
    assert!(conferir_mescla(&sem_chave, &mescla.campos).is_ok());
}
