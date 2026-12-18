use super::*;
use crate::commands::notas_fiscais_xml::ler_xml_nota;
use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, Stream};

/// Texto extraído do DANFE e do DANFSe reais (dez/2026), com os dados pessoais e de clientes
/// trocados pelos mesmos fictícios das fixtures de XML.
const DANFE_TEXTO: &str = include_str!("../../tests/fixtures/notas_fiscais/danfe_nfe_texto.txt");
const DANFSE_TEXTO: &str = include_str!("../../tests/fixtures/notas_fiscais/danfse_texto.txt");
const NFE_XML: &[u8] = include_bytes!("../../tests/fixtures/notas_fiscais/nfe_400_real_2026.xml");
const NFSE_XML: &[u8] = include_bytes!("../../tests/fixtures/notas_fiscais/nfse_nacional_real_2026.xml");
const CHAVE_NFE: &str = "29261211222333000181550010000002661233634670";
const CHAVE_NFSE: &str = "292740822112223330001810000000000049261270000IXON8";
const CHAVE_NFCE: &str = "29241211222333000181650020000043211876543217";

/// O mesmo que o XML da mesma nota, sem os avisos.
fn sem_avisos(mut dados: DadosXmlNota) -> DadosXmlNota {
    dados.avisos.clear();
    dados
}

fn em_grupos(chave: &str) -> String {
    chave.as_bytes().chunks(4).map(|g| std::str::from_utf8(g).unwrap()).collect::<Vec<_>>().join(" ")
}

/// PDF fictício com o texto dado (Helvetica, WinAnsi), uma linha por `Tj`.
fn pdf_com_texto(texto: &str) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding",
    });
    let resources_id = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font_id } });
    let mut operacoes = vec![
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec!["F1".into(), 8.into()]),
        Operation::new("TL", vec![10.into()]),
        Operation::new("Td", vec![20.into(), 820.into()]),
    ];
    for linha in texto.lines() {
        let bytes: Vec<u8> = linha
            .chars()
            .map(|c| match c {
                '–' => 0x96,
                c if (c as u32) < 256 => c as u8,
                _ => b'?',
            })
            .collect();
        operacoes.push(Operation::new("Tj", vec![Object::String(bytes, lopdf::StringFormat::Literal)]));
        operacoes.push(Operation::new("T*", vec![]));
    }
    operacoes.push(Operation::new("ET", vec![]));
    pagina(&mut doc, pages_id, resources_id, Content { operations: operacoes })
}

fn pagina(doc: &mut Document, pages_id: lopdf::ObjectId, resources_id: lopdf::ObjectId, conteudo: Content) -> Vec<u8> {
    let content_id = doc.add_object(Stream::new(dictionary! {}, conteudo.encode().unwrap()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
        "Resources" => resources_id, "MediaBox" => vec![0.into(), 0.into(), 595.into(), 1500.into()],
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut saida = Vec::new();
    doc.save_to(&mut saida).unwrap();
    saida
}

/// PDF só com um retângulo desenhado (como uma página escaneada: nada de texto).
fn pdf_sem_texto() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let resources_id = doc.add_object(dictionary! {});
    let conteudo = Content {
        operations: vec![
            Operation::new("re", vec![10.into(), 10.into(), 100.into(), 100.into()]),
            Operation::new("f", vec![]),
        ],
    };
    pagina(&mut doc, pages_id, resources_id, conteudo)
}

/// PDF fictício com uma página por texto (Helvetica, WinAnsi).
fn pdf_com_paginas(textos: &[&str]) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding",
    });
    let resources_id = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font_id } });
    let mut kids: Vec<Object> = Vec::new();
    for texto in textos {
        let mut operacoes = vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 8.into()]),
            Operation::new("TL", vec![10.into()]),
            Operation::new("Td", vec![20.into(), 820.into()]),
        ];
        for linha in texto.lines() {
            let bytes: Vec<u8> =
                linha.chars().map(|c| if (c as u32) < 256 { c as u8 } else { b'?' }).collect();
            operacoes.push(Operation::new("Tj", vec![Object::String(bytes, lopdf::StringFormat::Literal)]));
            operacoes.push(Operation::new("T*", vec![]));
        }
        operacoes.push(Operation::new("ET", vec![]));
        let conteudo = Content { operations: operacoes };
        let content_id = doc.add_object(Stream::new(dictionary! {}, conteudo.encode().unwrap()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
            "Resources" => resources_id, "MediaBox" => vec![0.into(), 0.into(), 595.into(), 1500.into()],
        });
        kids.push(page_id.into());
    }
    let total = kids.len() as i64;
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => total }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut saida = Vec::new();
    doc.save_to(&mut saida).unwrap();
    saida
}

// ─── Texto (DANFE e DANFSe reais anonimizados) ──────────────────────────────

#[test]
fn danfe_real_preenche_o_mesmo_que_o_xml_da_nota() {
    let pdf = ler_texto_da_nota(DANFE_TEXTO).unwrap();
    assert!(pdf.avisos.is_empty(), "{:?}", pdf.avisos);
    assert_eq!(pdf, sem_avisos(ler_xml_nota(NFE_XML).unwrap()));
    assert_eq!(
        (pdf.tipo_documento.as_str(), pdf.numero.as_deref(), pdf.serie.as_deref(), pdf.chave_acesso.as_deref()),
        ("NFE", Some("266"), Some("1"), Some(CHAVE_NFE))
    );
    assert_eq!(pdf.valor_total.as_deref(), Some("234.00"));
    assert_eq!(pdf.data_emissao.as_deref(), Some("2026-12-16"));
    assert_eq!(pdf.emitente_nome.as_deref(), Some("EMITENTE EXEMPLO TECNOLOGIA LTDA"));
    assert_eq!(pdf.emitente_documento.as_deref(), Some("11222333000181"));
}

#[test]
fn danfse_real_do_padrao_nacional_preenche_o_mesmo_que_o_xml_da_nota() {
    let pdf = ler_texto_da_nota(DANFSE_TEXTO).unwrap();
    assert!(pdf.avisos.is_empty(), "{:?}", pdf.avisos);
    assert_eq!(pdf, sem_avisos(ler_xml_nota(NFSE_XML).unwrap()));
    assert_eq!(pdf.numero.as_deref(), Some("49"));
    assert_eq!(pdf.serie.as_deref(), Some("70000"));
    assert_eq!(pdf.chave_acesso.as_deref(), Some(CHAVE_NFSE));
    assert_eq!(pdf.valor_total.as_deref(), Some("120.00"));
    assert_eq!(pdf.data_emissao.as_deref(), Some("2026-12-16"));
    assert_eq!(
        pdf.emitente_nome.as_deref(),
        Some("PRESTADOR EXEMPLO DE ASSISTENCIA TECNICA EM PERIFERICOS LTDA")
    );
}

#[test]
fn nfce_sai_da_chave_e_os_rotulos_do_cupom() {
    // Sem PDF real de NFC-e para conferir: rótulos comuns do DANFE NFC-e (cupom).
    let texto = format!(
        "MERCADO EXEMPLO LTDA CNPJ: 11.222.333/0001-81 Documento Auxiliar da Nota Fiscal de Consumidor \
         Eletrônica Qtde. total de itens 3 Valor total R$ 89,70 Valor a Pagar R$ 89,70 \
         NFC-e nº 000004321 Série 002 Emissão 10/12/2024 10:31:05 Consulte pela Chave de Acesso em \
         www.sefaz.ba.gov.br {}",
        em_grupos(CHAVE_NFCE)
    );
    let dados = ler_texto_da_nota(&texto).unwrap();
    assert_eq!(dados.tipo_documento, "NFCE");
    assert_eq!(dados.numero.as_deref(), Some("4321"));
    assert_eq!(dados.serie.as_deref(), Some("2"));
    assert_eq!(dados.valor_total.as_deref(), Some("89.70"));
    assert_eq!(dados.data_emissao.as_deref(), Some("2024-12-10"));
    assert_eq!(dados.emitente_documento.as_deref(), Some("11222333000181"));
    // O cupom não tem canhoto: o nome do emitente fica para a pessoa.
    assert_eq!(dados.emitente_nome, None);
    assert_eq!(dados.avisos, ["Não encontrei no PDF: emitente. Preencha à mão."]);
}

#[test]
fn chave_com_cnpj_alfanumerico_tambem_e_achada() {
    let chave = "29261212ABC34501DE35550010000002661233634671";
    let dados = ler_texto_da_nota(&format!("CHAVE DE ACESSO {}", em_grupos(chave))).unwrap();
    assert_eq!(dados.chave_acesso.as_deref(), Some(chave));
    assert_eq!(dados.emitente_documento.as_deref(), Some("12ABC34501DE35"));
}

#[test]
fn sem_chave_valida_nao_preenche_nada() {
    let errada = format!("{}5", &CHAVE_NFE[..43]);
    for texto in [
        "VALOR TOTAL DA NOTA 234,00 DATA DE EMISSÃO 16/12/2026".to_string(),
        format!("CHAVE DE ACESSO {}", em_grupos(&errada)),
    ] {
        assert_eq!(ler_texto_da_nota(&texto).unwrap_err(), MSG_PDF_SEM_CHAVE, "{texto}");
    }
}

#[test]
fn rotulo_faltando_vira_aviso_e_o_resto_vem_da_chave() {
    let dados = ler_texto_da_nota(&format!("DANFE CHAVE DE ACESSO {}", em_grupos(CHAVE_NFE))).unwrap();
    assert_eq!((dados.numero.as_deref(), dados.serie.as_deref()), (Some("266"), Some("1")));
    assert_eq!(dados.avisos, ["Não encontrei no PDF: valor total, emissão, emitente. Preencha à mão."]);
}

#[test]
fn valores_e_datas_do_texto_sao_conferidos() {
    assert_eq!(valor_logo_apos("1.234,56 VALOR DO ICMS").as_deref(), Some("1234.56"));
    assert_eq!(valor_logo_apos("R$ 120,00 Desconto").as_deref(), Some("120.00"));
    assert_eq!(valor_logo_apos("R$120,00").as_deref(), Some("120.00"));
    for errado in ["12,3", "1.23,45", "abc", "1,234", "TOTAL DO ICMS / IPI BASE"] {
        assert_eq!(valor_logo_apos(errado), None, "{errado}");
    }
    assert_eq!(data_logo_apos("16/12/2026 15:23:10").as_deref(), Some("2026-12-16"));
    assert_eq!(data_logo_apos("31/02/2026"), None);
    assert_eq!(data_logo_apos("2026-12-16"), None);
}

// ─── PDF de ponta a ponta ───────────────────────────────────────────────────

#[test]
fn pdf_do_danfe_e_lido_de_ponta_a_ponta() {
    let pdf = pdf_com_texto(DANFE_TEXTO);
    assert!(pdf.starts_with(b"%PDF-"));
    assert_eq!(ler_pdf_nota(&pdf).unwrap(), ler_texto_da_nota(DANFE_TEXTO).unwrap());
}

#[test]
fn pdf_do_danfse_e_lido_de_ponta_a_ponta() {
    let dados = ler_pdf_nota(&pdf_com_texto(DANFSE_TEXTO)).unwrap();
    assert!(dados.avisos.is_empty(), "{:?}", dados.avisos);
    assert_eq!(dados, sem_avisos(ler_xml_nota(NFSE_XML).unwrap()));
}

#[test]
fn pdf_escaneado_sem_texto_avisa() {
    assert_eq!(ler_pdf_nota(&pdf_sem_texto()).unwrap_err(), MSG_PDF_SEM_TEXTO);
}

#[test]
fn pdf_malformado_ou_cortado_vira_aviso_sem_derrubar_o_app() {
    let inteiro = pdf_com_texto(DANFE_TEXTO);
    let casos: Vec<Vec<u8>> = vec![
        b"%PDF-1.7\nlixo".to_vec(),
        inteiro[..inteiro.len() / 2].to_vec(),
        inteiro[..40].to_vec(),
        [b"%PDF-1.7\n".as_slice(), &[0xFF; 4096]].concat(),
    ];
    for (i, bytes) in casos.iter().enumerate() {
        let erro = ler_pdf_nota(bytes).unwrap_err();
        assert!(
            [MSG_PDF_ILEGIVEL, MSG_PDF_SEM_TEXTO, MSG_PDF_SEM_CHAVE].contains(&erro.as_str()),
            "caso {i}: {erro}"
        );
    }
}

#[test]
fn pdf_de_varias_folhas_le_so_a_primeira_quando_ela_basta() {
    // Se lesse tudo, a chave da NFS-e da folha 2 ganharia (ela é procurada primeiro).
    let pdf = pdf_com_paginas(&[DANFE_TEXTO, DANFSE_TEXTO]);
    let dados = ler_pdf_nota(&pdf).unwrap();
    assert_eq!(dados.chave_acesso.as_deref(), Some(CHAVE_NFE));
    assert_eq!(dados, ler_texto_da_nota(DANFE_TEXTO).unwrap());
}

#[test]
fn chave_fora_da_primeira_folha_ainda_e_achada() {
    let pdf = pdf_com_paginas(&["FOLHA DE ROSTO SEM CHAVE", DANFE_TEXTO]);
    let dados = ler_pdf_nota(&pdf).unwrap();
    assert_eq!(dados.chave_acesso.as_deref(), Some(CHAVE_NFE));
    assert_eq!(dados.numero.as_deref(), Some("266"));
}

#[test]
fn primeira_folha_escaneada_e_o_resto_com_texto_ainda_e_lido() {
    let pdf = pdf_com_paginas(&["", DANFE_TEXTO]);
    assert_eq!(ler_pdf_nota(&pdf).unwrap().chave_acesso.as_deref(), Some(CHAVE_NFE));
}

#[test]
fn ler_pdf_exige_gerencia_como_ler_xml() {
    let fonte = include_str!("notas_fiscais.rs");
    let inicio = fonte.find("pub async fn ler_pdf_nota_fiscal(").expect("comando");
    let corpo: Vec<&str> = fonte[inicio..].lines().take(3).collect();
    assert!(corpo.iter().any(|l| l.contains("exigir_gerencia().await?")), "{corpo:?}");
}
