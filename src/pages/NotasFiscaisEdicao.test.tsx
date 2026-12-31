/**
 * Notas fiscais depois de salvas (migration 0077): NFC-e na lista, acrescentar o arquivo que falta,
 * trocar o XML e editar os dados, com as mesmas permissões e PIN de anexar/apagar.
 */
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import type { NotaFiscal, SensitivePermission } from "@/types";

const mocks = vi.hoisted(() => ({
  db: {
    listarNotasFiscais: vi.fn(),
    lerXmlNotaFiscal: vi.fn(),
    anexarNotaFiscal: vi.fn(),
    editarNotaFiscal: vi.fn(),
    acrescentarArquivoNotaFiscal: vi.fn(),
    excluirNotaFiscal: vi.fn(),
    abrirArquivoNotaFiscal: vi.fn(),
    baixarArquivoNotaFiscal: vi.fn(),
    listarClientes: vi.fn(),
  },
  permissoes: [] as SensitivePermission[],
  ensure: vi.fn(),
  erro: vi.fn(),
  status: { unlocked: true, active_profile_id: 1, active_empresa_id: 10 },
}));
vi.mock("@/lib/db", () => ({ db: mocks.db }));
vi.mock("@/hooks/useSensitiveAccess", () => ({
  useSensitiveAccess: () => ({
    status: mocks.status,
    ensureSensitiveAccess: mocks.ensure,
    hasPermission: (p: SensitivePermission) => mocks.permissoes.includes(p),
  }),
}));
vi.mock("@/hooks/useNotification", () => ({ useNotification: () => ({ error: mocks.erro, success: vi.fn(), warning: vi.fn() }) }));

import NotasFiscais from "./NotasFiscais";
import { NotasFiscaisDaOs } from "@/components/notas-fiscais/NotasFiscaisDaOs";

const CHAVE = "35241111222333000181550010000123451123456784";
const CHAVE_NFCE = "29241211222333000181650020000043211876543217";
const VERSAO = "2026-12-17T10:00:00.000000Z";
/** Chave real (anonimizada) de uma NFS-e do Padrão Nacional: 50 posições, com letras. */
const CHAVE_NFSE = "292740822112223330001810000000000049261270000IXON8";

/** Nota só com PDF, digitada à mão. */
const soPdf: NotaFiscal = {
  id: 7, equipamento_id: null, equipamento_resumo: null, cliente_id: null, cliente_nome: null,
  tipo_documento: "NFE", numero: "12345", serie: null, chave_acesso: null, valor_total: 460,
  data_emissao: "2024-11-18", emitente_nome: "Fornecedor Exemplo", emitente_documento: null,
  observacao: null, criado_por_nome: "Financeiro", criado_em: null, atualizado_em: VERSAO,
  campos_do_xml: [],
  arquivos: [{ id: 70, tipo: "PDF", nome_original: "nf.pdf", tamanho_bytes: 1000 }],
};

/** NFC-e com PDF e XML, campos lidos do XML. */
const comXml: NotaFiscal = {
  ...soPdf,
  id: 8, tipo_documento: "NFCE", numero: "4321", serie: "2", chave_acesso: CHAVE_NFCE, valor_total: 89.7,
  emitente_nome: "Mercado Exemplo", emitente_documento: "11222333000181",
  campos_do_xml: ["numero", "serie", "chave_acesso", "valor_total"],
  arquivos: [
    { id: 80, tipo: "PDF", nome_original: "nfce.pdf", tamanho_bytes: 1000 },
    { id: 81, tipo: "XML", nome_original: "nfce.xml", tamanho_bytes: 900 },
  ],
};

const FINANCEIRO: SensitivePermission[] = ["FINANCIAL_ACTIONS", "VIEW_EXPENSES"];

function renderizar() {
  return render(<MemoryRouter><NotasFiscais /></MemoryRouter>);
}

async function abrirMenu(emitente: string) {
  const linha = (await screen.findByText(emitente)).closest("tr")!;
  await userEvent.click(within(linha).getByRole("combobox"));
  return linha;
}

beforeAll(() => {
  HTMLElement.prototype.hasPointerCapture = () => false;
  HTMLElement.prototype.scrollIntoView = () => undefined;
});

beforeEach(() => {
  vi.clearAllMocks();
  sessionStorage.clear();
  mocks.permissoes = [...FINANCEIRO];
  mocks.status = { unlocked: true, active_profile_id: 1, active_empresa_id: 10 };
  mocks.ensure.mockResolvedValue(true);
  mocks.db.listarNotasFiscais.mockResolvedValue({ itens: [soPdf, comXml], total: 2 });
  mocks.db.listarClientes.mockResolvedValue([]);
});

describe("tipo da nota na lista", () => {
  it("mostra NF-e e NFC-e com número e série", async () => {
    renderizar();
    const nfce = (await screen.findByText("Mercado Exemplo")).closest("tr")!;
    expect(nfce).toHaveTextContent("NFC-e 4321-2");
    expect((screen.getByText("Fornecedor Exemplo")).closest("tr")!).toHaveTextContent("NF-e 12345");
  });
});

describe("acrescentar e trocar arquivo", () => {
  it("nota só com PDF: acrescenta o XML com PIN, sem apagar a nota, e mostra o que mudou", async () => {
    mocks.db.acrescentarArquivoNotaFiscal.mockResolvedValue({
      campos_atualizados: ["serie", "chave_acesso"],
      avisos: ["Valor total: mantido o valor digitado à mão (460.00); o XML traz 467.40."],
    });
    renderizar();
    await abrirMenu("Fornecedor Exemplo");
    expect(await screen.findByRole("option", { name: "Trocar PDF" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("option", { name: "Acrescentar XML" }));
    expect(mocks.ensure).toHaveBeenCalledWith(expect.objectContaining({ permission: "FINANCIAL_ACTIONS", title: "Acrescentar XML" }));

    const dialogo = await screen.findByRole("dialog");
    expect(dialogo).toHaveTextContent("O XML preenche os campos vazios");
    await userEvent.upload(within(dialogo).getByLabelText("Escolher o XML da nota"), new File(["<nfeProc/>"], "nf.xml", { type: "text/xml" }));
    await userEvent.click(within(dialogo).getByRole("button", { name: "Acrescentar XML" }));

    await waitFor(() => expect(mocks.db.acrescentarArquivoNotaFiscal).toHaveBeenCalledTimes(1));
    expect(mocks.db.acrescentarArquivoNotaFiscal).toHaveBeenCalledWith({
      nota_id: 7,
      versao: VERSAO,
      substituir: false,
      arquivo: { nome: "nf.xml", conteudo_base64: btoa("<nfeProc/>") },
    });
    expect(mocks.db.excluirNotaFiscal).not.toHaveBeenCalled();
    expect(mocks.db.anexarNotaFiscal).not.toHaveBeenCalled();
    // O aviso do campo digitado à mão fica na tela até a pessoa fechar.
    expect(await within(dialogo).findByRole("status")).toHaveTextContent("mantido o valor digitado à mão");
    await userEvent.click(within(dialogo).getByRole("button", { name: "Fechar" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(mocks.db.listarNotasFiscais.mock.calls.length).toBeGreaterThanOrEqual(2);
  });

  it("nota com XML: \"Trocar XML\" substitui; arquivo de outro tipo é recusado antes de enviar", async () => {
    mocks.db.acrescentarArquivoNotaFiscal.mockResolvedValue({ campos_atualizados: ["numero"], avisos: [] });
    renderizar();
    await abrirMenu("Mercado Exemplo");
    expect(screen.queryByRole("option", { name: "Acrescentar XML" })).not.toBeInTheDocument();
    await userEvent.click(await screen.findByRole("option", { name: "Trocar XML" }));
    const dialogo = await screen.findByRole("dialog");
    expect(dialogo).toHaveTextContent("O XML atual é substituído");

    const seletor = within(dialogo).getByLabelText("Escolher o XML da nota");
    await userEvent.upload(seletor, new File(["%PDF-1.7"], "nota.pdf", { type: "application/pdf" }), { applyAccept: false });
    expect(within(dialogo).getByRole("alert")).toHaveTextContent("escolha um arquivo .xml");
    await userEvent.click(within(dialogo).getByRole("button", { name: "Trocar XML" }));
    expect(mocks.db.acrescentarArquivoNotaFiscal).not.toHaveBeenCalled();

    await userEvent.upload(seletor, new File(["<nfeProc/>"], "nfce-v2.xml", { type: "text/xml" }));
    await userEvent.click(within(dialogo).getByRole("button", { name: "Trocar XML" }));
    await waitFor(() => expect(mocks.db.acrescentarArquivoNotaFiscal).toHaveBeenCalledWith(expect.objectContaining({ nota_id: 8, versao: comXml.atualizado_em, substituir: true })));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("falha do armazenamento fica no diálogo com a mensagem do backend", async () => {
    mocks.db.acrescentarArquivoNotaFiscal.mockRejectedValue("Não foi possível guardar nf.xml: Armazenamento de notas indisponível. Nada foi salvo.");
    renderizar();
    await abrirMenu("Fornecedor Exemplo");
    await userEvent.click(await screen.findByRole("option", { name: "Acrescentar XML" }));
    const dialogo = await screen.findByRole("dialog");
    await userEvent.upload(within(dialogo).getByLabelText("Escolher o XML da nota"), new File(["<a/>"], "nf.xml"));
    await userEvent.click(within(dialogo).getByRole("button", { name: "Acrescentar XML" }));
    expect(await within(dialogo).findByRole("alert")).toHaveTextContent("Nada foi salvo");
  });

  it("PIN negado não abre o diálogo", async () => {
    mocks.ensure.mockResolvedValue(false);
    renderizar();
    await abrirMenu("Fornecedor Exemplo");
    await userEvent.click(await screen.findByRole("option", { name: "Acrescentar XML" }));
    await waitFor(() => expect(mocks.ensure).toHaveBeenCalled());
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });
});

describe("editar nota", () => {
  it("abre preenchida, diz o que veio do XML e envia a versão vista para o backend", async () => {
    mocks.db.editarNotaFiscal.mockResolvedValue(undefined);
    renderizar();
    await abrirMenu("Mercado Exemplo");
    await userEvent.click(await screen.findByRole("option", { name: "Editar nota" }));
    expect(mocks.ensure).toHaveBeenCalledWith(expect.objectContaining({ permission: "FINANCIAL_ACTIONS", title: "Editar nota fiscal" }));

    const dialogo = await screen.findByRole("dialog", { name: "Editar nota fiscal" });
    expect(dialogo).toHaveTextContent("Vieram do XML: número, série, chave de acesso e valor total.");
    expect(within(dialogo).queryByLabelText("Escolher arquivos da nota")).not.toBeInTheDocument();
    expect(within(dialogo).getByLabelText("Número")).toHaveValue("4321");
    expect(within(dialogo).getByLabelText("Chave de acesso")).toHaveValue(CHAVE_NFCE);
    expect(within(dialogo).getByLabelText("Tipo")).toHaveTextContent("NFC-e");

    await userEvent.clear(within(dialogo).getByLabelText("Emitente"));
    await userEvent.type(within(dialogo).getByLabelText("Emitente"), "Mercado Corrigido");
    await userEvent.type(within(dialogo).getByLabelText("OS"), "28");
    await userEvent.click(within(dialogo).getByRole("button", { name: "Salvar" }));

    await waitFor(() => expect(mocks.db.editarNotaFiscal).toHaveBeenCalledTimes(1));
    expect(mocks.db.editarNotaFiscal).toHaveBeenCalledWith(expect.objectContaining({
      id: 8,
      versao: VERSAO,
      tipo_documento: "NFCE",
      numero: "4321",
      serie: "2",
      chave_acesso: CHAVE_NFCE,
      valor_total: 89.7,
      emitente_nome: "Mercado Corrigido",
      equipamento_id: 28,
    }));
    expect(mocks.db.editarNotaFiscal.mock.calls[0][0]).not.toHaveProperty("arquivos");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("conflito com outro computador fica no diálogo, sem fechar", async () => {
    mocks.db.editarNotaFiscal.mockRejectedValue("Esta nota foi alterada em outro computador. Feche, confira os dados novos e edite de novo.");
    renderizar();
    await abrirMenu("Fornecedor Exemplo");
    await userEvent.click(await screen.findByRole("option", { name: "Editar nota" }));
    const dialogo = await screen.findByRole("dialog", { name: "Editar nota fiscal" });
    await userEvent.click(within(dialogo).getByRole("button", { name: "Salvar" }));
    expect(await within(dialogo).findByRole("alert")).toHaveTextContent("outro computador");
    expect(screen.getByRole("dialog", { name: "Editar nota fiscal" })).toBeInTheDocument();
  });

  it("NF-e com chave de NFC-e é recusada na tela, como no backend", async () => {
    renderizar();
    await abrirMenu("Fornecedor Exemplo");
    await userEvent.click(await screen.findByRole("option", { name: "Editar nota" }));
    const dialogo = await screen.findByRole("dialog", { name: "Editar nota fiscal" });
    await userEvent.type(within(dialogo).getByLabelText("Chave de acesso"), CHAVE_NFCE);
    await userEvent.click(within(dialogo).getByRole("button", { name: "Salvar" }));
    expect(await within(dialogo).findByText(/troque o tipo para NFC-e/)).toBeInTheDocument();
    expect(mocks.db.editarNotaFiscal).not.toHaveBeenCalled();
    // Com a chave de NF-e, passa.
    mocks.db.editarNotaFiscal.mockResolvedValue(undefined);
    await userEvent.clear(within(dialogo).getByLabelText("Chave de acesso"));
    await userEvent.type(within(dialogo).getByLabelText("Chave de acesso"), CHAVE);
    await userEvent.click(within(dialogo).getByRole("button", { name: "Salvar" }));
    await waitFor(() => expect(mocks.db.editarNotaFiscal).toHaveBeenCalledWith(expect.objectContaining({ chave_acesso: CHAVE })));
  });
});

describe("NFS-e do Padrão Nacional", () => {
  it("anexar: a chave de 50 posições com letras vem do XML e vai inteira para o backend", async () => {
    mocks.db.lerXmlNotaFiscal.mockResolvedValue({
      tipo_documento: "NFSE", numero: "49", serie: "70000", chave_acesso: CHAVE_NFSE, valor_total: "120.00",
      data_emissao: "2026-12-16", emitente_nome: "Prestador Exemplo", emitente_documento: "11222333000181", avisos: [],
    });
    mocks.db.anexarNotaFiscal.mockResolvedValue(10);
    renderizar();
    await userEvent.click(await screen.findByRole("button", { name: "Anexar nota" }));
    const dialogo = await screen.findByRole("dialog");
    await userEvent.upload(within(dialogo).getByLabelText("Escolher arquivos da nota"), new File(["<NFSe/>"], "nfse.xml", { type: "text/xml" }));
    await waitFor(() => expect(within(dialogo).getByLabelText("Chave de acesso")).toHaveValue(CHAVE_NFSE));
    expect(within(dialogo).getByLabelText("Tipo")).toHaveTextContent("NFS-e");
    await userEvent.click(within(dialogo).getByRole("button", { name: "Anexar nota" }));
    await waitFor(() => expect(mocks.db.anexarNotaFiscal).toHaveBeenCalledWith(expect.objectContaining({
      tipo_documento: "NFSE", numero: "49", serie: "70000", chave_acesso: CHAVE_NFSE, valor_total: 120,
    })));
  });

  it("editar: chave digitada em minúsculas e com espaços é aceita; curta é recusada", async () => {
    mocks.db.listarNotasFiscais.mockResolvedValue({ itens: [{ ...soPdf, tipo_documento: "NFSE", numero: "49" }], total: 1 });
    mocks.db.editarNotaFiscal.mockResolvedValue(undefined);
    renderizar();
    await abrirMenu("Fornecedor Exemplo");
    await userEvent.click(await screen.findByRole("option", { name: "Editar nota" }));
    const dialogo = await screen.findByRole("dialog", { name: "Editar nota fiscal" });
    const campo = within(dialogo).getByLabelText("Chave de acesso");
    await userEvent.type(campo, CHAVE_NFSE.slice(0, 30));
    await userEvent.click(within(dialogo).getByRole("button", { name: "Salvar" }));
    expect(await within(dialogo).findByText(/são 50 posições/)).toBeInTheDocument();
    expect(mocks.db.editarNotaFiscal).not.toHaveBeenCalled();
    await userEvent.clear(campo);
    await userEvent.type(campo, CHAVE_NFSE.toLowerCase().replace(/(.{4})/g, "$1 "));
    await userEvent.click(within(dialogo).getByRole("button", { name: "Salvar" }));
    await waitFor(() => expect(mocks.db.editarNotaFiscal).toHaveBeenCalledWith(expect.objectContaining({ chave_acesso: CHAVE_NFSE })));
  });
});

describe("CNPJ alfanumérico", () => {
  it("editar: CNPJ e chave com letras vão normalizados ao backend; DV errado fica na tela", async () => {
    mocks.db.editarNotaFiscal.mockResolvedValue(undefined);
    renderizar();
    await abrirMenu("Fornecedor Exemplo");
    await userEvent.click(await screen.findByRole("option", { name: "Editar nota" }));
    const dialogo = await screen.findByRole("dialog", { name: "Editar nota fiscal" });
    const documento = within(dialogo).getByLabelText("CNPJ ou CPF");
    await userEvent.clear(documento);
    await userEvent.type(documento, "12.ABC.345/01DE-36");
    await userEvent.click(within(dialogo).getByRole("button", { name: "Salvar" }));
    expect(await within(dialogo).findByText(/CNPJ ou CPF inválido/)).toBeInTheDocument();
    expect(mocks.db.editarNotaFiscal).not.toHaveBeenCalled();
    await userEvent.clear(documento);
    await userEvent.type(documento, "12.abc.345/01de-35");
    const chave = within(dialogo).getByLabelText("Chave de acesso");
    await userEvent.clear(chave);
    await userEvent.type(chave, "2926 1212ab c345 01de 3555 0010 0000 0266 1233 6346 71");
    await userEvent.click(within(dialogo).getByRole("button", { name: "Salvar" }));
    await waitFor(() => expect(mocks.db.editarNotaFiscal).toHaveBeenCalledWith(expect.objectContaining({
      emitente_documento: "12ABC34501DE35", chave_acesso: "29261212ABC34501DE35550010000002661233634671",
    })));
  });

  it("editar abre com o documento mascarado e salva sem máscara", async () => {
    mocks.db.editarNotaFiscal.mockResolvedValue(undefined);
    mocks.db.listarNotasFiscais.mockResolvedValue({ itens: [{ ...soPdf, emitente_documento: "12ABC34501DE35" }], total: 1 });
    renderizar();
    await abrirMenu("Fornecedor Exemplo");
    await userEvent.click(await screen.findByRole("option", { name: "Editar nota" }));
    const dialogo = await screen.findByRole("dialog", { name: "Editar nota fiscal" });
    expect(within(dialogo).getByLabelText("CNPJ ou CPF")).toHaveValue("12.ABC.345/01DE-35");
    await userEvent.click(within(dialogo).getByRole("button", { name: "Salvar" }));
    await waitFor(() => expect(mocks.db.editarNotaFiscal).toHaveBeenCalledWith(expect.objectContaining({ emitente_documento: "12ABC34501DE35" })));
  });

  it("lista mostra o CNPJ com letras formatado", async () => {
    mocks.db.listarNotasFiscais.mockResolvedValue({ itens: [{ ...soPdf, emitente_documento: "12ABC34501DE35" }], total: 1 });
    renderizar();
    expect(await screen.findByText("12.ABC.345/01DE-35")).toBeInTheDocument();
  });
});

describe("permissões", () => {
  it("quem só consulta baixa, mas não edita, não acrescenta nem troca arquivo", async () => {
    mocks.permissoes = ["VIEW_EXPENSES"];
    renderizar();
    await abrirMenu("Mercado Exemplo");
    expect(await screen.findByRole("option", { name: "Baixar XML" })).toBeInTheDocument();
    for (const nome of ["Editar nota", "Trocar XML", "Trocar PDF", "Acrescentar XML", "Apagar nota"]) {
      expect(screen.queryByRole("option", { name: nome })).not.toBeInTheDocument();
    }
  });

  it("na aba da OS, o financeiro também edita e acrescenta arquivo", async () => {
    mocks.db.listarNotasFiscais.mockResolvedValue({ itens: [{ ...soPdf, equipamento_id: 28 }], total: 1 });
    render(<MemoryRouter><NotasFiscaisDaOs equipamentoId={28} resumo="OS #28 Zebra ZT230" /></MemoryRouter>);
    const item = (await screen.findByText(/Fornecedor Exemplo/)).closest("li")!;
    await userEvent.click(within(item).getByRole("combobox"));
    expect(await screen.findByRole("option", { name: "Editar nota" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "Acrescentar XML" })).toBeInTheDocument();
  });
});
