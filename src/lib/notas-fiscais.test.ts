import { describe, expect, it } from "vitest";
import {
  camposDoXml,
  chaveAcessoValida,
  formatarChave,
  juntarArquivos,
  MAX_BYTES_NOTA,
  podeGerenciarNotas,
  podeVerNotas,
  tipoDoArquivo,
} from "@/lib/notas-fiscais";
import { notaFiscalSchema } from "@/lib/validations";
import type { SensitivePermission } from "@/types";

// Mesma chave da fixture Rust (src-tauri/tests/fixtures/notas_fiscais/nfe_400_proc.xml).
const CHAVE = "35241111222333000181550010000123451123456784";

function arquivo(nome: string, tamanho = 10): File {
  return new File([new Uint8Array(tamanho)], nome);
}

const perfil = (...permissoes: SensitivePermission[]) => (p: SensitivePermission) => permissoes.includes(p);

describe("notas fiscais: regras da tela", () => {
  it("chave de acesso: 44 dígitos e DV módulo 11, igual ao backend", () => {
    expect(chaveAcessoValida(CHAVE)).toBe(true);
    expect(chaveAcessoValida(`${CHAVE.slice(0, 43)}5`)).toBe(false);
    expect(chaveAcessoValida(CHAVE.slice(0, 43))).toBe(false);
    expect(chaveAcessoValida("29090511222333000181550010000004561000001235")).toBe(true);
    expect(formatarChave(CHAVE)).toBe("3524 1111 2223 3300 0181 5500 1000 0123 4511 2345 6784");
  });

  it("aceita só PDF e XML, um de cada; o novo substitui o do mesmo tipo", () => {
    expect(tipoDoArquivo("NF.PDF")).toBe("PDF");
    expect(tipoDoArquivo("nf.xml")).toBe("XML");
    expect(tipoDoArquivo("foto.jpg")).toBeNull();
    const pdf = arquivo("a.pdf");
    const outroPdf = arquivo("b.pdf");
    const xml = arquivo("a.xml");
    const { arquivos, recusados } = juntarArquivos([pdf], [xml, outroPdf, arquivo("c.jpg"), arquivo("vazio.xml", 0), arquivo("g.pdf", MAX_BYTES_NOTA + 1)]);
    expect(arquivos).toEqual([outroPdf, xml]);
    expect(recusados).toHaveLength(3);
  });

  it("XML lido vira campos do formulário (valor sem float no caminho do backend)", () => {
    expect(camposDoXml({
      tipo_documento: "NFE", numero: "12345", serie: "1", chave_acesso: CHAVE, valor_total: "467.40",
      data_emissao: "2024-11-18", emitente_nome: "Fornecedor", emitente_documento: "11222333000181", avisos: [],
    })).toEqual({
      tipo_documento: "NFE", numero: "12345", serie: "1", chave_acesso: CHAVE, valor_total: 467.4,
      data_emissao: "2024-11-18", emitente_nome: "Fornecedor", emitente_documento: "11222333000181",
    });
    expect(camposDoXml({
      tipo_documento: "NFSE", numero: null, serie: null, chave_acesso: null, valor_total: null,
      data_emissao: null, emitente_nome: null, emitente_documento: null, avisos: [],
    })).toEqual({ tipo_documento: "NFSE" });
  });

  it("schema exige número e confere chave e documento", () => {
    const base = { tipo_documento: "NFE" as const, numero: "1" };
    expect(notaFiscalSchema.safeParse(base).success).toBe(true);
    expect(notaFiscalSchema.safeParse({ ...base, numero: " " }).success).toBe(false);
    expect(notaFiscalSchema.safeParse({ ...base, chave_acesso: CHAVE }).success).toBe(true);
    expect(notaFiscalSchema.safeParse({ ...base, chave_acesso: `${CHAVE.slice(0, 43)}0` }).success).toBe(false);
    expect(notaFiscalSchema.safeParse({ ...base, emitente_documento: "11.222.333/0001-81" }).success).toBe(true);
    expect(notaFiscalSchema.safeParse({ ...base, emitente_documento: "123" }).success).toBe(false);
  });

  it("quem vê: Consultar despesas; quem anexa/apaga: também Ações financeiras", () => {
    const financeiro = perfil("FINANCIAL_ACTIONS", "VIEW_EXPENSES", "PREPARE_QUOTES");
    const tecnico = perfil("STOCK_CONTROL", "PREPARE_QUOTES", "FINANCIAL_ACTIONS");
    const recepcao = perfil("MANAGE_STATUS_LINKS");
    expect([podeVerNotas(financeiro), podeGerenciarNotas(financeiro)]).toEqual([true, true]);
    expect([podeVerNotas(tecnico), podeGerenciarNotas(tecnico)]).toEqual([false, false]);
    expect([podeVerNotas(recepcao), podeGerenciarNotas(recepcao)]).toEqual([false, false]);
    expect(podeGerenciarNotas(perfil("VIEW_EXPENSES"))).toBe(false);
  });
});

describe("NFC-e e campos do XML (0077)", () => {
  it("tipo e modelo da chave precisam combinar, como no backend", async () => {
    const { conflitoTipoChave, modeloDaChave, rotuloTipoDocumento } = await import("./notas-fiscais");
    const nfce = "29241211222333000181650020000043211876543217";
    const nfe = "35241111222333000181550010000123451123456784";
    expect(modeloDaChave(nfce)).toBe("65");
    expect(modeloDaChave(nfe)).toBe("55");
    expect(modeloDaChave("123")).toBeNull();
    expect(conflitoTipoChave("NFE", nfce)).toMatch(/NFC-e/);
    expect(conflitoTipoChave("NFCE", nfe)).toMatch(/NF-e/);
    expect(conflitoTipoChave("NFCE", nfce)).toBeNull();
    expect(conflitoTipoChave("OUTRO", nfce)).toBeNull();
    expect(rotuloTipoDocumento("NFCE")).toBe("NFC-e");
  });

  it("lista os campos em português", async () => {
    const { listarCampos } = await import("./notas-fiscais");
    expect(listarCampos(["numero"])).toBe("número");
    expect(listarCampos(["numero", "chave_acesso", "valor_total"])).toBe("número, chave de acesso e valor total");
    expect(listarCampos([])).toBe("");
  });
});

describe("chave da NFS-e do Padrão Nacional", () => {
  it("50 posições com letras; NF-e continua com 44 dígitos e DV", async () => {
    const { chaveNfseValida, erroDaChave, formatarChave, normalizarChave } = await import("./notas-fiscais");
    const nfse = "292740822112223330001810000000000049261270000IXON8";
    expect(chaveNfseValida(nfse)).toBe(true);
    expect(chaveNfseValida(nfse.slice(0, 49))).toBe(false);
    expect(chaveNfseValida(nfse.toLowerCase())).toBe(false);
    expect(normalizarChave("NFSE", " 2927-4082 ixon8 ")).toBe("29274082IXON8");
    expect(normalizarChave("NFE", "3524 1111 ab")).toBe("35241111AB");
    expect(erroDaChave("NFSE", nfse.toLowerCase())).toBeNull();
    expect(erroDaChave("NFSE", nfse.slice(0, 30))).toMatch(/50 posições/);
    expect(erroDaChave("NFE", nfse)).toMatch(/44 posições/);
    expect(erroDaChave("NFE", "")).toBeNull();
    expect(formatarChave(nfse)).toBe("2927 4082 2112 2233 3000 1810 0000 0000 0049 2612 7000 0IXO N8");
  });
});

describe("CNPJ alfanumérico (IN RFB 2.229/2024)", () => {
  // Exemplo oficial da Receita; a chave é a NF-e da fixture com esse CNPJ (mesma do teste Rust).
  const CNPJ = "12ABC34501DE35";
  const CHAVE_ALFA = "29261212ABC34501DE35550010000002661233634671";

  it("CNPJ com letras confere pelos DVs (ASCII − 48); o numérico e o CPF continuam valendo", async () => {
    const { formatarDocumentoNota } = await import("./notas-fiscais");
    const { cnpjValido, cpfValido, documentoValido } = await import("./documento");
    expect(cnpjValido(CNPJ)).toBe(true);
    expect(cnpjValido("11222333000181")).toBe(true);
    expect(cpfValido("12345678909")).toBe(true);
    for (const errado of ["12ABC34501DE36", "12ABC34501DE3A", "12abc34501de35", "AAAAAAAAAAAAAA", "11111111111", "123"]) {
      expect(documentoValido(errado)).toBe(false);
    }
    expect(formatarDocumentoNota(CNPJ)).toBe("12.ABC.345/01DE-35");
    expect(formatarDocumentoNota("12345678909")).toBe("123.456.789-09");
  });

  it("chave de NF-e aceita letras só no CNPJ do emitente", async () => {
    const { erroDaChave, modeloDaChave } = await import("./notas-fiscais");
    expect(chaveAcessoValida(CHAVE_ALFA)).toBe(true);
    expect(chaveAcessoValida(`${CHAVE_ALFA.slice(0, 43)}0`)).toBe(false);
    const letraNoNumero = `${CHAVE_ALFA.slice(0, 34)}A${CHAVE_ALFA.slice(35, 43)}`;
    expect([..."0123456789"].some((dv) => chaveAcessoValida(letraNoNumero + dv))).toBe(false);
    expect(erroDaChave("NFE", CHAVE_ALFA.toLowerCase())).toBeNull();
    expect(modeloDaChave(CHAVE_ALFA)).toBe("55");
  });

  it("schema aceita o CNPJ com letras digitado com máscara e minúsculas; DV errado é recusado", () => {
    const base = { tipo_documento: "NFE" as const, numero: "1" };
    expect(notaFiscalSchema.safeParse({ ...base, emitente_documento: "12.abc.345/01de-35" }).success).toBe(true);
    expect(notaFiscalSchema.safeParse({ ...base, emitente_documento: "12.ABC.345/01DE-36" }).success).toBe(false);
    expect(notaFiscalSchema.safeParse({ ...base, emitente_documento: "11.222.333/0001-82" }).success).toBe(false);
  });
});
