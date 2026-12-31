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
const nota: NotaFiscal = {
  id: 7, equipamento_id: 28, equipamento_resumo: "OS #28 Zebra ZT230", cliente_id: 3, cliente_nome: "Cliente Exemplo",
  tipo_documento: "NFE", numero: "12345", serie: "1", chave_acesso: CHAVE, valor_total: 467.4,
  data_emissao: "2024-11-18", emitente_nome: "Fornecedor Exemplo", emitente_documento: "11222333000181",
  observacao: null, criado_por_nome: "Financeiro", criado_em: null, atualizado_em: "2026-12-17T10:00:00.000000Z",
  arquivos: [{ id: 70, tipo: "PDF", nome_original: "nf.pdf", tamanho_bytes: 1000 }, { id: 71, tipo: "XML", nome_original: "nf.xml", tamanho_bytes: 900 }],
};

const FINANCEIRO: SensitivePermission[] = ["FINANCIAL_ACTIONS", "VIEW_EXPENSES"];

function renderizar() {
  return render(<MemoryRouter><NotasFiscais /></MemoryRouter>);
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
  mocks.db.listarNotasFiscais.mockResolvedValue({ itens: [nota], total: 1 });
  mocks.db.listarClientes.mockResolvedValue([]);
});

describe("Notas fiscais", () => {
  it("lista as notas com OS, cliente, arquivos e valor", async () => {
    renderizar();
    const linha = (await screen.findByText("Fornecedor Exemplo")).closest("tr")!;
    expect(within(linha).getByRole("link", { name: "OS #28 Zebra ZT230" })).toHaveAttribute("href", "/equipamentos/28");
    expect(linha).toHaveTextContent("Cliente Exemplo");
    expect(linha).toHaveTextContent("PDF · XML");
    expect(linha).toHaveTextContent(/R\$\s*467,40/);
    expect(mocks.db.listarNotasFiscais).toHaveBeenCalledWith(expect.objectContaining({ pagina: 1 }));
  });

  it("nota sem arquivo oferece acrescentar PDF e mantém XML no menu", async () => {
    mocks.db.listarNotasFiscais.mockResolvedValue({ itens: [{ ...nota, arquivos: [] }], total: 1 });
    renderizar();
    const linha = (await screen.findByText("Fornecedor Exemplo")).closest("tr")!;
    expect(within(linha).getByRole("cell", { name: "—" })).toBeInTheDocument();
    await userEvent.click(within(linha).getByRole("button", { name: "Acrescentar arquivo" }));
    expect(await screen.findByRole("dialog", { name: "Acrescentar PDF" })).toBeInTheDocument();
    expect(mocks.ensure).toHaveBeenCalledWith(expect.objectContaining({ permission: "FINANCIAL_ACTIONS" }));
    expect(mocks.db.baixarArquivoNotaFiscal).not.toHaveBeenCalled();
  });

  it("nota sem arquivo fica indisponível para quem só consulta", async () => {
    mocks.permissoes = ["VIEW_EXPENSES"];
    mocks.db.listarNotasFiscais.mockResolvedValue({ itens: [{ ...nota, arquivos: [] }], total: 1 });
    renderizar();
    expect(await screen.findByRole("button", { name: "Sem arquivo disponível" })).toBeDisabled();
    expect(screen.queryByRole("button", { name: "Baixar XML" })).not.toBeInTheDocument();
  });

  it("financeiro vê o único CTA \"Anexar nota\"; quem só consulta não vê", async () => {
    const { unmount } = renderizar();
    expect(await screen.findByRole("button", { name: "Anexar nota" })).toBeInTheDocument();
    unmount();
    mocks.permissoes = ["VIEW_EXPENSES"];
    renderizar();
    await screen.findByText("Fornecedor Exemplo");
    expect(screen.queryByRole("button", { name: "Anexar nota" })).not.toBeInTheDocument();
    expect(screen.getByText(/Você pode ver e baixar as notas/)).toBeInTheDocument();
  });

  it("busca vai para o backend e volta à página 1", async () => {
    renderizar();
    await screen.findByText("Fornecedor Exemplo");
    await userEvent.type(screen.getByRole("textbox", { name: "Buscar nota fiscal" }), "12345");
    await waitFor(() => expect(mocks.db.listarNotasFiscais).toHaveBeenLastCalledWith(expect.objectContaining({ busca: "12345", pagina: 1 })));
  });

  it("lista vazia mostra o estado de primeira vez com o CTA", async () => {
    mocks.db.listarNotasFiscais.mockResolvedValue({ itens: [], total: 0 });
    renderizar();
    expect(await screen.findByText("Nenhuma nota fiscal ainda")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Anexar nota" })).toBeInTheDocument();
  });

  it("falha ao carregar mostra o erro do backend e tentar de novo", async () => {
    mocks.db.listarNotasFiscais.mockRejectedValueOnce("Perfil sem permissão");
    renderizar();
    expect(await screen.findByText("Perfil sem permissão")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Tentar novamente" }));
    expect(await screen.findByText("Fornecedor Exemplo")).toBeInTheDocument();
  });

  it("limpa as notas ao trocar perfil/empresa e ignora a resposta atrasada da sessão anterior", async () => {
    let resolver!: (valor: { itens: NotaFiscal[]; total: number }) => void;
    mocks.db.listarNotasFiscais.mockImplementationOnce(() => new Promise((resolve) => { resolver = resolve; }));
    const view = renderizar();
    mocks.status = { unlocked: true, active_profile_id: 2, active_empresa_id: 20 };
    view.rerender(<MemoryRouter><NotasFiscais /></MemoryRouter>);
    await screen.findByText("Fornecedor Exemplo");
    resolver({ itens: [{ ...nota, id: 99, emitente_nome: "Empresa anterior" }], total: 1 });
    await waitFor(() => expect(screen.queryByText("Empresa anterior")).not.toBeInTheDocument());
    expect(screen.getByText("Fornecedor Exemplo")).toBeInTheDocument();
    expect(mocks.db.listarNotasFiscais).toHaveBeenCalledTimes(2);
  });

  it("anexar: o XML preenche os campos para conferência e o envio leva os dois arquivos", async () => {
    mocks.db.lerXmlNotaFiscal.mockResolvedValue({
      tipo_documento: "NFE", numero: "12345", serie: "1", chave_acesso: CHAVE, valor_total: "467.40",
      data_emissao: "2024-11-18", emitente_nome: "Fornecedor Exemplo", emitente_documento: "11222333000181", avisos: [],
    });
    mocks.db.anexarNotaFiscal.mockResolvedValue(8);
    renderizar();
    await userEvent.click(await screen.findByRole("button", { name: "Anexar nota" }));
    const dialogo = await screen.findByRole("dialog");
    const seletor = within(dialogo).getByLabelText("Escolher arquivos da nota");
    await userEvent.upload(seletor, [
      new File(["%PDF-1.7"], "nf.pdf", { type: "application/pdf" }),
      new File(["<nfeProc/>"], "nf.xml", { type: "text/xml" }),
    ]);
    expect(await within(dialogo).findByText(/Campos preenchidos pelo XML/)).toBeInTheDocument();
    expect(within(dialogo).getByLabelText("Número")).toHaveValue("12345");
    expect(within(dialogo).getByLabelText("Chave de acesso")).toHaveValue(CHAVE);
    await userEvent.type(within(dialogo).getByLabelText("OS"), "28");
    await userEvent.click(within(dialogo).getByRole("button", { name: "Anexar nota" }));
    await waitFor(() => expect(mocks.db.anexarNotaFiscal).toHaveBeenCalledTimes(1));
    const input = mocks.db.anexarNotaFiscal.mock.calls[0][0];
    expect(input).toMatchObject({ equipamento_id: 28, numero: "12345", chave_acesso: CHAVE, valor_total: 467.4, data_emissao: "2024-11-18" });
    expect(input.arquivos.map((a: { nome: string }) => a.nome)).toEqual(["nf.pdf", "nf.xml"]);
    expect(input.arquivos[0].conteudo_base64).toBe(btoa("%PDF-1.7"));
  });

  it("ao substituir XML remove campos XML anteriores ausentes no novo, preservando edição manual", async () => {
    mocks.db.lerXmlNotaFiscal
      .mockResolvedValueOnce({ tipo_documento: "NFE", numero: "12345", chave_acesso: CHAVE, avisos: [] })
      .mockResolvedValueOnce({ tipo_documento: "NFSE", numero: "77", avisos: [] });
    renderizar();
    await userEvent.click(await screen.findByRole("button", { name: "Anexar nota" }));
    const dialogo = await screen.findByRole("dialog");
    const seletor = within(dialogo).getByLabelText("Escolher arquivos da nota");
    await userEvent.upload(seletor, new File(["<nfe/>"], "primeira.xml"));
    await waitFor(() => expect(within(dialogo).getByLabelText("Chave de acesso")).toHaveValue(CHAVE));
    await userEvent.clear(within(dialogo).getByLabelText("Número"));
    await userEvent.type(within(dialogo).getByLabelText("Número"), "manual");
    await userEvent.upload(seletor, new File(["<nfse/>"], "segunda.xml"));
    await waitFor(() => expect(within(dialogo).getByLabelText("Tipo")).toHaveTextContent("NFS-e"));
    expect(within(dialogo).getByLabelText("Chave de acesso")).toHaveValue("");
    expect(within(dialogo).getByLabelText("Número")).toHaveValue("manual");
  });

  it("XML que não é NF-e só avisa; o operador preenche e salva", async () => {
    mocks.db.lerXmlNotaFiscal.mockRejectedValue("O XML não é de uma NF-e nem de uma NFS-e reconhecida.");
    mocks.db.anexarNotaFiscal.mockResolvedValue(9);
    renderizar();
    await userEvent.click(await screen.findByRole("button", { name: "Anexar nota" }));
    const dialogo = await screen.findByRole("dialog");
    await userEvent.upload(within(dialogo).getByLabelText("Escolher arquivos da nota"), new File(["<pedido/>"], "x.xml"));
    expect(await within(dialogo).findByText(/Preencha os campos à mão/)).toBeInTheDocument();
    await userEvent.click(within(dialogo).getByRole("button", { name: "Anexar nota" }));
    expect(await within(dialogo).findByText("Informe o número da nota.")).toBeInTheDocument();
    expect(mocks.db.anexarNotaFiscal).not.toHaveBeenCalled();
    await userEvent.type(within(dialogo).getByLabelText("Número"), "55");
    await userEvent.click(within(dialogo).getByRole("button", { name: "Anexar nota" }));
    await waitFor(() => expect(mocks.db.anexarNotaFiscal).toHaveBeenCalledWith(expect.objectContaining({ numero: "55" })));
  });

  it("falha do armazenamento fica no diálogo, com a mensagem do backend", async () => {
    mocks.db.anexarNotaFiscal.mockRejectedValue("Não foi possível guardar nf.pdf: Armazenamento de notas indisponível. Nada foi salvo.");
    renderizar();
    await userEvent.click(await screen.findByRole("button", { name: "Anexar nota" }));
    const dialogo = await screen.findByRole("dialog");
    await userEvent.upload(within(dialogo).getByLabelText("Escolher arquivos da nota"), new File(["%PDF-1.7"], "nf.pdf"));
    await userEvent.type(within(dialogo).getByLabelText("Número"), "1");
    await userEvent.click(within(dialogo).getByRole("button", { name: "Anexar nota" }));
    expect(await within(dialogo).findByRole("alert")).toHaveTextContent("Nada foi salvo");
  });

  it("apagar pede PIN e confirmação explícita antes de chamar o backend", async () => {
    mocks.db.excluirNotaFiscal.mockResolvedValue(undefined);
    renderizar();
    const linha = (await screen.findByText("Fornecedor Exemplo")).closest("tr")!;
    await userEvent.click(within(linha).getByRole("combobox"));
    await userEvent.click(await screen.findByRole("option", { name: "Apagar nota" }));
    expect(mocks.ensure).toHaveBeenCalledWith(expect.objectContaining({ permission: "FINANCIAL_ACTIONS" }));
    const confirmacao = await screen.findByRole("alertdialog");
    expect(mocks.db.excluirNotaFiscal).not.toHaveBeenCalled();
    await userEvent.click(within(confirmacao).getByRole("button", { name: "Apagar nota" }));
    await waitFor(() => expect(mocks.db.excluirNotaFiscal).toHaveBeenCalledWith(7));
  });

  it("quem só consulta não tem \"Apagar nota\" no menu", async () => {
    mocks.permissoes = ["VIEW_EXPENSES"];
    renderizar();
    const linha = (await screen.findByText("Fornecedor Exemplo")).closest("tr")!;
    await userEvent.click(within(linha).getByRole("combobox"));
    expect(await screen.findByRole("option", { name: "Baixar XML" })).toBeInTheDocument();
    expect(screen.queryByRole("option", { name: "Apagar nota" })).not.toBeInTheDocument();
  });
});

describe("aba Notas fiscais da OS", () => {
  it("lista só as notas da OS e anexa já vinculada a ela", async () => {
    mocks.db.listarNotasFiscais.mockResolvedValue({ itens: [], total: 0 });
    render(<MemoryRouter><NotasFiscaisDaOs equipamentoId={28} resumo="OS #28 Zebra ZT230" /></MemoryRouter>);
    expect(await screen.findByText("Nenhuma nota fiscal nesta OS")).toBeInTheDocument();
    expect(mocks.db.listarNotasFiscais).toHaveBeenCalledWith(expect.objectContaining({ equipamento_id: 28 }));
    await userEvent.click(screen.getByRole("button", { name: "Anexar nota" }));
    const dialogo = await screen.findByRole("dialog");
    expect(dialogo).toHaveTextContent("Vinculada a OS #28 Zebra ZT230");
    expect(within(dialogo).queryByLabelText("OS")).not.toBeInTheDocument();
  });
});
