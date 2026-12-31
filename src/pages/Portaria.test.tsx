import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import type { PortariaAssunto, PortariaConcorrente, PortariaConfig, PortariaContato, PortariaSessaoResumo, SensitivePermission } from "@/types";
import { diasParaHorario, horarioParaDias, validarHorario } from "@/lib/portaria";
import { distribuirMudancas, recarregarTodas } from "@/lib/ao-vivo";

const mocks = vi.hoisted(() => ({
  db: {
    portariaListarSessoes: vi.fn(),
    portariaEncerrarAtendimento: vi.fn(),
    portariaListarAssuntos: vi.fn(),
    portariaSalvarAssunto: vi.fn(),
    portariaListarConcorrentes: vi.fn(),
    portariaAdicionarConcorrente: vi.fn(),
    portariaRemoverConcorrente: vi.fn(),
    portariaListarContatos: vi.fn(),
    portariaExcluirContato: vi.fn(),
    portariaObterConfig: vi.fn(),
    portariaSalvarConfig: vi.fn(),
  },
  permissoes: [] as SensitivePermission[],
  ensure: vi.fn(),
  sucesso: vi.fn(),
  erro: vi.fn(),
  status: { unlocked: true, active_profile_id: 5, active_empresa_id: 10 },
}));
vi.mock("@/lib/db", () => ({ db: mocks.db }));
vi.mock("@/hooks/useSensitiveAccess", () => ({
  useSensitiveAccess: () => ({
    status: mocks.status,
    ensureSensitiveAccess: mocks.ensure,
    hasPermission: (p: SensitivePermission) => mocks.permissoes.includes(p),
  }),
}));
vi.mock("@/hooks/useNotification", () => ({
  useNotification: () => ({ success: mocks.sucesso, error: mocks.erro, warning: vi.fn(), info: vi.fn() }),
}));

import Portaria from "./Portaria";

const sessao: PortariaSessaoResumo = {
  id: 41, empresaId: 10, protocolo: "PT-261222-001", estado: "ENCAMINHADA", telefoneWa: "5571988887777",
  nomePerfil: "Fulano", cnpj: "11222333000181", razaoSocial: "Gráfica Exemplo LTDA", nomeContato: "Maria",
  whatsappContato: "5571988887777", situacaoCnpj: "ATIVA", assuntoCodigo: "ORCAMENTO", responsaveis: ["Aline"],
  marcacoes: ["SEM_CNPJ", "CONCORRENTE"], reconhecidoAutoos: false, ultimaEntradaEm: "2026-12-22 10:15:00-03",
  encaminhadaEm: "2026-12-22 10:16:00-03", pendentes: 0,
};
const encerrada: PortariaSessaoResumo = { ...sessao, id: 42, protocolo: "PT-261221-004", estado: "ENCERRADA", marcacoes: ["FORMULARIO_ABANDONADO"] };

const assunto: PortariaAssunto = {
  id: 6, empresaId: 10, codigo: "PROJETOS", rotulo: "Projetos", descricao: "RFID e coletor de dados",
  responsaveis: ["Medeiros"], whatsappEncaminhamentoNome: "Medeiros", whatsappEncaminhamentoTelefone: "5571982235050",
  ordem: 6, ativo: true, atualizadoEm: "2026-12-20 09:00:00-03",
};
const concorrente: PortariaConcorrente = { id: 3, empresaId: 10, cnpj: "11444777000161", nome: "Rival SA", observacao: null, criadoEm: "2026-12-01 09:00:00-03" };
const contato: PortariaContato = {
  id: 77, empresaId: 10, cnpj: "11222333000181", razaoSocial: "Gráfica Exemplo LTDA", nomeFantasia: null, situacaoCnpj: "ATIVA",
  nomeContato: "Maria", whatsappContato: "5571988887777", marcacoes: [], verificadoEm: null,
  criadoEm: "2026-12-20 10:00:00-03", atualizadoEm: "2026-12-22 10:00:00-03",
};
const config: PortariaConfig = {
  empresaId: 10, phoneNumberId: "123456", wabaId: "999", flowId: null, ativa: false, modoObservacao: true,
  fuso: "America/Bahia", horario: { seg_sex: [["08:00", "12:00"], ["13:00", "17:00"]] }, feriados: ["2026-12-25"],
  atrasoPrimeiraRespostaS: 20, sessaoExpiraHoras: 24, lembreteAposMin: 30, retencaoMeses: 12,
  criadoEm: "2026-12-01 09:00:00-03", atualizadoEm: "2026-12-01 09:00:00-03",
};

function renderizar() {
  return render(<MemoryRouter><Portaria /></MemoryRouter>);
}

async function abrirAba(user: ReturnType<typeof userEvent.setup>, nome: string) {
  await user.click(screen.getByRole("tab", { name: nome }));
}

beforeAll(() => {
  HTMLElement.prototype.hasPointerCapture = () => false;
  HTMLElement.prototype.scrollIntoView = () => undefined;
});

beforeEach(() => {
  vi.clearAllMocks();
  sessionStorage.clear();
  mocks.permissoes = ["COMMUNICATION_SETTINGS", "DELETE_RECORDS"];
  mocks.status = { unlocked: true, active_profile_id: 5, active_empresa_id: 10 };
  mocks.ensure.mockResolvedValue(true);
  mocks.db.portariaListarSessoes.mockResolvedValue([sessao, encerrada]);
  mocks.db.portariaEncerrarAtendimento.mockResolvedValue("ENCERRADA");
  mocks.db.portariaListarAssuntos.mockResolvedValue([assunto]);
  mocks.db.portariaSalvarAssunto.mockImplementation(async (input) => ({ id: 6, ...input }));
  mocks.db.portariaListarConcorrentes.mockResolvedValue([concorrente]);
  mocks.db.portariaAdicionarConcorrente.mockResolvedValue({ ...concorrente, id: 4 });
  mocks.db.portariaRemoverConcorrente.mockResolvedValue(undefined);
  mocks.db.portariaListarContatos.mockResolvedValue({ itens: [contato], tem_mais: false });
  mocks.db.portariaExcluirContato.mockResolvedValue(undefined);
  mocks.db.portariaObterConfig.mockResolvedValue(config);
  mocks.db.portariaSalvarConfig.mockImplementation(async (input) => ({ ...config, ...input }));
});

describe("Portaria Digital", () => {
  it("mostra as cinco abas e abre em Atendimentos", async () => {
    renderizar();
    for (const nome of ["Atendimentos", "Assuntos e responsáveis", "Concorrentes", "Contatos (LGPD)", "Configuração e feriados"]) {
      expect(screen.getByRole("tab", { name: nome })).toBeInTheDocument();
    }
    expect(await screen.findByText("PT-261222-001")).toBeInTheDocument();
    expect(mocks.db.portariaListarSessoes).toHaveBeenCalledWith(10, undefined, undefined, 101, 0);
  });

  it("lista sessões com estado, empresa, assunto e marcações (concorrente primeiro)", async () => {
    renderizar();
    const linha = (await screen.findByText("PT-261222-001")).closest("tr")!;
    expect(within(linha).getByText("Encaminhada")).toBeInTheDocument();
    expect(linha).toHaveTextContent("Gráfica Exemplo LTDA");
    expect(linha).toHaveTextContent("11.222.333/0001-81");
    expect(linha).toHaveTextContent("ORCAMENTO");
    expect(linha).toHaveTextContent("→ Aline");
    const marcacoes = within(within(linha).getByRole("list", { name: "Marcações" })).getAllByRole("listitem");
    expect(marcacoes.map((m) => m.textContent)).toEqual(["Concorrente", "Sem CNPJ"]);
    expect(within(marcacoes[0]).getByText("Concorrente").className).toContain("status-bad");
    const fechada = screen.getByText("PT-261221-004").closest("tr")!;
    expect(within(fechada).getByText("Formulário abandonado")).toBeInTheDocument();
    expect(within(fechada).queryByRole("button", { name: /Encerrar/ })).not.toBeInTheDocument();
  });

  it("filtra por estado", async () => {
    const user = userEvent.setup();
    renderizar();
    await screen.findByText("PT-261222-001");
    await user.click(screen.getByRole("button", { name: "Atendimento humano" }));
    await waitFor(() => expect(mocks.db.portariaListarSessoes).toHaveBeenLastCalledWith(10, "EM_ATENDIMENTO_HUMANO", undefined, 101, 0));
    expect(screen.getByRole("button", { name: "Atendimento humano" })).toHaveAttribute("aria-pressed", "true");
  });

  it("encerra o atendimento depois da confirmação e recarrega a lista", async () => {
    const user = userEvent.setup();
    renderizar();
    await user.click(await screen.findByRole("button", { name: "Encerrar atendimento PT-261222-001" }));
    const dialogo = await screen.findByRole("alertdialog");
    expect(dialogo).toHaveTextContent("Encerrar o atendimento PT-261222-001?");
    await user.click(within(dialogo).getByRole("button", { name: "Encerrar atendimento" }));
    await waitFor(() => expect(mocks.db.portariaEncerrarAtendimento).toHaveBeenCalledWith(10, 41, 5));
    await waitFor(() => expect(mocks.db.portariaListarSessoes).toHaveBeenCalledTimes(2));
    expect(mocks.sucesso).toHaveBeenCalledWith("Triagem WhatsApp", expect.stringContaining("PT-261222-001"), "Encerrar atendimento");
  });

  it("mostra o erro do backend ao falhar o encerramento", async () => {
    const user = userEvent.setup();
    mocks.db.portariaEncerrarAtendimento.mockRejectedValue(new Error("Sessão já encerrada"));
    renderizar();
    await user.click(await screen.findByRole("button", { name: "Encerrar atendimento PT-261222-001" }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Encerrar atendimento" }));
    await waitFor(() => expect(mocks.erro).toHaveBeenCalledWith("Triagem WhatsApp", "Encerrar atendimento", expect.any(Error)));
  });

  it("edita um assunto com limite de 24 caracteres no rótulo", async () => {
    const user = userEvent.setup();
    renderizar();
    await abrirAba(user, "Assuntos e responsáveis");
    await user.click(await screen.findByRole("button", { name: "Editar assunto Projetos" }));
    const rotulo = screen.getByLabelText("Rótulo");
    await user.clear(rotulo);
    await user.type(rotulo, "Projetos especiais RFID longos");
    expect(screen.getByRole("button", { name: "Salvar" })).toBeDisabled();
    expect(screen.getByText("30/24")).toBeInTheDocument();
    await user.clear(rotulo);
    await user.type(rotulo, "Projetos RFID");
    const responsaveis = screen.getByLabelText("Responsáveis");
    await user.clear(responsaveis);
    await user.type(responsaveis, "Medeiros, Ivan, medeiros");
    const whatsapp = screen.getByLabelText("WhatsApp de encaminhamento (opcional)");
    expect(whatsapp).toHaveValue("5571982235050");
    await user.clear(whatsapp);
    await user.type(whatsapp, "(71) 98421-4556");
    await user.click(screen.getByRole("switch", { name: "Mostrar no menu" }));
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    await waitFor(() => expect(mocks.db.portariaSalvarAssunto).toHaveBeenCalledWith({
      empresaId: 10, codigo: "PROJETOS", rotulo: "Projetos RFID", descricao: "RFID e coletor de dados",
      responsaveis: ["Medeiros", "Ivan"],
      whatsappEncaminhamentoNome: "Medeiros", whatsappEncaminhamentoTelefone: "5571984214556",
      ordem: 6, ativo: false, esperadoAtualizadoEm: "2026-12-20 09:00:00-03",
    }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("conflito ao salvar assunto mostra o erro e recarrega o assunto com o token novo", async () => {
    const user = userEvent.setup();
    mocks.db.portariaSalvarAssunto.mockRejectedValueOnce(new Error(
      "Conflito de concorrência: o assunto foi alterado em outro computador (ou já existe com este código). Recarregue a lista antes de salvar novamente.",
    ));
    renderizar();
    await abrirAba(user, "Assuntos e responsáveis");
    await user.click(await screen.findByRole("button", { name: "Editar assunto Projetos" }));
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("alterado em outro computador");
    expect(mocks.db.portariaSalvarAssunto).toHaveBeenCalledWith(expect.objectContaining({ esperadoAtualizadoEm: "2026-12-20 09:00:00-03" }));

    mocks.db.portariaListarAssuntos.mockResolvedValue([{ ...assunto, rotulo: "Projetos RFID", atualizadoEm: "2026-12-22 11:00:00-03" }]);
    await user.click(screen.getByRole("button", { name: "Recarregar assunto" }));
    await waitFor(() => expect(screen.getByLabelText("Rótulo")).toHaveValue("Projetos RFID"));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    await waitFor(() => expect(mocks.db.portariaSalvarAssunto).toHaveBeenLastCalledWith(
      expect.objectContaining({ rotulo: "Projetos RFID", esperadoAtualizadoEm: "2026-12-22 11:00:00-03" }),
    ));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("sem permissão de comunicação, assuntos ficam só para leitura", async () => {
    const user = userEvent.setup();
    mocks.permissoes = [];
    renderizar();
    await abrirAba(user, "Assuntos e responsáveis");
    expect(await screen.findByText("Projetos")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Editar assunto/ })).not.toBeInTheDocument();
    expect(screen.getByText(/Configurar comunicação externa/)).toBeInTheDocument();
  });

  it("adiciona e remove concorrente", async () => {
    const user = userEvent.setup();
    renderizar();
    await abrirAba(user, "Concorrentes");
    expect(await screen.findByText("Rival SA")).toBeInTheDocument();
    expect(screen.getByText(/O cliente nunca é avisado/)).toBeInTheDocument();

    await user.type(screen.getByLabelText("CNPJ"), "11.222.333/0001-81");
    await user.type(screen.getByLabelText("Nome (opcional)"), "Outra Gráfica");
    await user.click(screen.getByRole("button", { name: "Adicionar" }));
    await waitFor(() => expect(mocks.db.portariaAdicionarConcorrente).toHaveBeenCalledWith(10, "11.222.333/0001-81", "Outra Gráfica", null, 5));
    await waitFor(() => expect(screen.getByLabelText("CNPJ")).toHaveValue(""));

    await user.click(screen.getByRole("button", { name: "Remover concorrente 11.444.777/0001-61" }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Remover" }));
    await waitFor(() => expect(mocks.db.portariaRemoverConcorrente).toHaveBeenCalledWith(10, 3));
  });

  it("CNPJ do concorrente fica em maiúsculas e com máscara enquanto a pessoa digita", async () => {
    const user = userEvent.setup();
    renderizar();
    await abrirAba(user, "Concorrentes");
    const campo = await screen.findByLabelText("CNPJ");
    await user.type(campo, "12abc");
    expect(campo).toHaveValue("12.ABC");
    await user.type(campo, "34501de35");
    expect(campo).toHaveValue("12.ABC.345/01DE-35");
  });

  it("recusa CNPJ incompleto sem chamar o backend", async () => {
    const user = userEvent.setup();
    renderizar();
    await abrirAba(user, "Concorrentes");
    await user.type(await screen.findByLabelText("CNPJ"), "1234");
    await user.click(screen.getByRole("button", { name: "Adicionar" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("14 posições");
    expect(mocks.db.portariaAdicionarConcorrente).not.toHaveBeenCalled();
  });

  it("exclui contato (LGPD) com PIN e confirmação explícita", async () => {
    const user = userEvent.setup();
    renderizar();
    await abrirAba(user, "Contatos (LGPD)");
    await user.click(await screen.findByRole("button", { name: "Excluir contato Gráfica Exemplo LTDA (LGPD)" }));
    expect(mocks.ensure).toHaveBeenCalledWith(expect.objectContaining({ permission: "DELETE_RECORDS" }));
    const dialogo = await screen.findByRole("alertdialog");
    expect(dialogo).toHaveTextContent("não dá para desfazer");
    await user.click(within(dialogo).getByRole("button", { name: "Excluir definitivamente" }));
    await waitFor(() => expect(mocks.db.portariaExcluirContato).toHaveBeenCalledWith(10, 77));
  });

  it("PIN recusado não abre a confirmação nem exclui", async () => {
    const user = userEvent.setup();
    mocks.ensure.mockResolvedValue(false);
    renderizar();
    await abrirAba(user, "Contatos (LGPD)");
    await user.click(await screen.findByRole("button", { name: /Excluir contato/ }));
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(mocks.db.portariaExcluirContato).not.toHaveBeenCalled();
  });

  it("salva configuração com toggles, horário e feriados", async () => {
    const user = userEvent.setup();
    renderizar();
    await abrirAba(user, "Configuração e feriados");
    expect(await screen.findByLabelText("Identificador do número de WhatsApp")).toHaveValue("123456");
    expect(screen.getByText("Desligada")).toBeInTheDocument();

    await user.click(screen.getByRole("switch", { name: "Triagem ativa" }));
    expect(screen.getByText("Em observação")).toBeInTheDocument();
    await user.click(screen.getByRole("switch", { name: "Modo observação" }));
    expect(screen.getByText("Respondendo clientes")).toBeInTheDocument();

    // Sábado de manhã.
    await user.click(screen.getByRole("button", { name: "Adicionar faixa em Sábado" }));
    const inicioSab = screen.getByLabelText("Sábado: início da faixa 1");
    const fimSab = screen.getByLabelText("Sábado: fim da faixa 1");
    await user.clear(fimSab);
    await user.type(fimSab, "12:00");
    expect(inicioSab).toHaveValue("08:00");

    await user.click(screen.getByRole("button", { name: "Remover feriado 25/12/2026" }));
    await user.type(screen.getByLabelText("Data"), "01012027");
    await user.click(screen.getByRole("button", { name: "Adicionar feriado" }));
    expect(within(screen.getByRole("list", { name: "Feriados" })).getByText("01/01/2027")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Salvar configuração" }));
    await waitFor(() => expect(mocks.db.portariaSalvarConfig).toHaveBeenCalledWith({
      empresaId: 10, phoneNumberId: "123456", wabaId: "999", flowId: null, ativa: true, modoObservacao: false,
      fuso: "America/Bahia",
      horario: { seg_sex: [["08:00", "12:00"], ["13:00", "17:00"]], sab: [["08:00", "12:00"]] },
      feriados: ["2027-01-01"], atrasoPrimeiraRespostaS: 20, sessaoExpiraHoras: 24, lembreteAposMin: 30, retencaoMeses: 12,
      atualizadoEm: "2026-12-01 09:00:00-03",
    }));
    expect(mocks.sucesso).toHaveBeenCalledWith("Triagem WhatsApp", "Configuração da triagem salva.", "Salvar configuração");
  });

  it("mostra a mensagem amigável quando o número já é do envio central", async () => {
    const user = userEvent.setup();
    mocks.db.portariaSalvarConfig.mockRejectedValue(new Error("Este número já está configurado no envio central ou em outra portaria."));
    renderizar();
    await abrirAba(user, "Configuração e feriados");
    await user.click(await screen.findByRole("button", { name: "Salvar configuração" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("envio central");
  });

  it("valida o horário antes de salvar", async () => {
    const user = userEvent.setup();
    renderizar();
    await abrirAba(user, "Configuração e feriados");
    const fim = await screen.findByLabelText("Segunda: fim da faixa 1");
    await user.clear(fim);
    await user.type(fim, "07:00");
    await user.click(screen.getByRole("button", { name: "Salvar configuração" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Segunda: o início (08:00) precisa ser antes do fim (07:00).");
    expect(mocks.db.portariaSalvarConfig).not.toHaveBeenCalled();
  });

  it("primeira gravação da configuração vai sem token de concorrência", async () => {
    const user = userEvent.setup();
    mocks.db.portariaObterConfig.mockResolvedValue(null);
    renderizar();
    await abrirAba(user, "Configuração e feriados");
    await user.type(await screen.findByLabelText("Identificador do número de WhatsApp"), "555");
    await user.click(screen.getByRole("button", { name: "Salvar configuração" }));
    await waitFor(() => expect(mocks.db.portariaSalvarConfig).toHaveBeenCalledWith(
      expect.objectContaining({ phoneNumberId: "555", atualizadoEm: null }),
    ));
  });

  it("conflito de concorrência mostra o erro e recarrega a configuração ao pedir", async () => {
    const user = userEvent.setup();
    mocks.db.portariaSalvarConfig.mockRejectedValue(new Error(
      "Conflito de concorrência: a configuração da portaria foi alterada em outro computador. Recarregue a configuração antes de salvar novamente.",
    ));
    renderizar();
    await abrirAba(user, "Configuração e feriados");
    await user.click(await screen.findByRole("switch", { name: "Triagem ativa" }));
    await user.click(screen.getByRole("button", { name: "Salvar configuração" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("alterada em outro computador");
    mocks.db.portariaObterConfig.mockResolvedValue({ ...config, ativa: false, atualizadoEm: "2026-12-22 11:00:00-03" });
    await user.click(screen.getByRole("button", { name: "Recarregar configuração" }));
    await waitFor(() => expect(mocks.db.portariaObterConfig).toHaveBeenCalledTimes(2));
    expect(await screen.findByText("Desligada")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Salvar configuração" }));
    await waitFor(() => expect(mocks.db.portariaSalvarConfig).toHaveBeenLastCalledWith(
      expect.objectContaining({ atualizadoEm: "2026-12-22 11:00:00-03" }),
    ));
  });

  it("trocar de aba com a configuração pela metade pergunta antes de descartar", async () => {
    const user = userEvent.setup();
    renderizar();
    await abrirAba(user, "Configuração e feriados");
    await user.click(await screen.findByRole("switch", { name: "Triagem ativa" }));

    await abrirAba(user, "Concorrentes");
    const dialogo = await screen.findByRole("alertdialog");
    expect(dialogo).toHaveTextContent("Sair sem salvar?");
    await user.click(within(dialogo).getByRole("button", { name: "Continuar editando" }));
    expect(screen.getByRole("tab", { name: "Configuração e feriados" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByText("Em observação")).toBeInTheDocument();

    await abrirAba(user, "Concorrentes");
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Sair sem salvar" }));
    await waitFor(() => expect(screen.getByRole("tab", { name: "Concorrentes" })).toHaveAttribute("aria-selected", "true"));
    expect(await screen.findByText("Rival SA")).toBeInTheDocument();

    await abrirAba(user, "Configuração e feriados");
    expect(await screen.findByText("Desligada")).toBeInTheDocument();
    expect(mocks.db.portariaSalvarConfig).not.toHaveBeenCalled();
  });

  it("trocar de aba com a configuração limpa não pergunta", async () => {
    const user = userEvent.setup();
    renderizar();
    await abrirAba(user, "Configuração e feriados");
    await screen.findByLabelText("Identificador do número de WhatsApp");
    await abrirAba(user, "Concorrentes");
    expect(await screen.findByText("Rival SA")).toBeInTheDocument();
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });

  it("atendimentos recarregam em segundo plano quando uma sessão muda por fora", async () => {
    renderizar();
    expect(await screen.findByText("PT-261222-001")).toBeInTheDocument();
    const nova: PortariaSessaoResumo = { ...sessao, id: 43, protocolo: "PT-261222-002", estado: "AGUARDANDO_ASSUNTO" };
    mocks.db.portariaListarSessoes.mockResolvedValue([nova, sessao, encerrada]);
    distribuirMudancas([{ tabela: "portaria_sessoes", id: 43, referencia: null, operacao: "I" }]);
    expect(await screen.findByText("PT-261222-002")).toBeInTheDocument();
    expect(mocks.db.portariaListarSessoes).toHaveBeenLastCalledWith(10, undefined, undefined, 101, 0, true);
  });

  it("falha na recarga ao vivo mantém a lista de atendimentos", async () => {
    renderizar();
    expect(await screen.findByText("PT-261222-001")).toBeInTheDocument();
    mocks.db.portariaListarSessoes.mockRejectedValue(new Error("Acesso sensível bloqueado. Informe o PIN para continuar."));
    recarregarTodas();
    await waitFor(() => expect(mocks.db.portariaListarSessoes).toHaveBeenCalledTimes(2));
    expect(screen.getByText("PT-261222-001")).toBeInTheDocument();
    expect(screen.queryByText(/Acesso sensível bloqueado/)).not.toBeInTheDocument();
  });

  it("com mais de uma página, \"Carregar mais\" busca a próxima e a recarga ao vivo mantém as duas", async () => {
    const user = userEvent.setup();
    const lista = Array.from({ length: 130 }, (_, i): PortariaSessaoResumo => ({
      ...sessao, id: 1000 + i, protocolo: `PT-P-${String(i).padStart(3, "0")}`,
    }));
    mocks.db.portariaListarSessoes.mockImplementation(async (_e, _s, _b, limite: number, offset: number) => lista.slice(offset, offset + limite));
    renderizar();
    expect(await screen.findByText("PT-P-099")).toBeInTheDocument();
    expect(screen.queryByText("PT-P-100")).not.toBeInTheDocument();
    expect(screen.getByText(/Mostrando os 100 atendimentos mais recentes/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Carregar mais" }));
    expect(await screen.findByText("PT-P-129")).toBeInTheDocument();
    expect(mocks.db.portariaListarSessoes).toHaveBeenLastCalledWith(10, undefined, undefined, 101, 100);
    expect(screen.queryByRole("button", { name: "Carregar mais" })).not.toBeInTheDocument();
    expect(screen.queryByText(/Mostrando os/)).not.toBeInTheDocument();

    mocks.db.portariaListarSessoes.mockClear();
    distribuirMudancas([{ tabela: "portaria_sessoes", id: 1000, referencia: null, operacao: "U" }]);
    await waitFor(() => expect(mocks.db.portariaListarSessoes).toHaveBeenCalledWith(10, undefined, undefined, 101, 100, true));
    expect(mocks.db.portariaListarSessoes).toHaveBeenCalledWith(10, undefined, undefined, 101, 0, true);
    expect(screen.getByText("PT-P-129")).toBeInTheDocument();
  });

  it("mudar o filtro volta à primeira página", async () => {
    const user = userEvent.setup();
    const lista = Array.from({ length: 150 }, (_, i): PortariaSessaoResumo => ({
      ...sessao, id: 2000 + i, protocolo: `PT-F-${String(i).padStart(3, "0")}`,
    }));
    mocks.db.portariaListarSessoes.mockImplementation(async (_e, _s, _b, limite: number, offset: number) => lista.slice(offset, offset + limite));
    renderizar();
    await user.click(await screen.findByRole("button", { name: "Carregar mais" }));
    expect(await screen.findByText("PT-F-149")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Atendimento humano" }));
    await waitFor(() => expect(mocks.db.portariaListarSessoes).toHaveBeenLastCalledWith(10, "EM_ATENDIMENTO_HUMANO", undefined, 101, 0));
    await waitFor(() => expect(screen.queryByText("PT-F-149")).not.toBeInTheDocument());
    expect(screen.getByRole("button", { name: "Carregar mais" })).toBeInTheDocument();
  });

  it("mudança de outra tabela não recarrega os atendimentos", async () => {
    renderizar();
    expect(await screen.findByText("PT-261222-001")).toBeInTheDocument();
    distribuirMudancas([{ tabela: "equipamentos", id: 1, referencia: null, operacao: "U" }]);
    await new Promise((r) => setTimeout(r, 20));
    expect(mocks.db.portariaListarSessoes).toHaveBeenCalledTimes(1);
  });

  it("contatos recarregam em segundo plano quando um contato muda por fora", async () => {
    const user = userEvent.setup();
    renderizar();
    await abrirAba(user, "Contatos (LGPD)");
    const excluir = { name: "Excluir contato Gráfica Exemplo LTDA (LGPD)" };
    expect(await screen.findByRole("button", excluir)).toBeInTheDocument();
    mocks.db.portariaListarContatos.mockResolvedValue({ itens: [], tem_mais: false });
    distribuirMudancas([{ tabela: "portaria_contatos", id: 77, referencia: null, operacao: "D" }]);
    await waitFor(() => expect(mocks.db.portariaListarContatos).toHaveBeenLastCalledWith(10, undefined, 100, 0, true));
    await waitFor(() => expect(screen.queryByRole("button", excluir)).not.toBeInTheDocument());
  });

  it("contatos: \"Carregar mais\" pede a próxima página pelo offset e acumula a lista", async () => {
    const user = userEvent.setup();
    const lista = Array.from({ length: 130 }, (_, i): PortariaContato => ({
      ...contato, id: 2000 + i, razaoSocial: `Empresa C-${String(i).padStart(3, "0")}`,
    }));
    mocks.db.portariaListarContatos.mockImplementation(async (_e, _b, limite: number, offset: number) => ({
      itens: lista.slice(offset, offset + limite),
      tem_mais: offset + limite < lista.length,
    }));
    renderizar();
    await abrirAba(user, "Contatos (LGPD)");
    expect(await screen.findByText("Empresa C-099")).toBeInTheDocument();
    expect(screen.queryByText("Empresa C-100")).not.toBeInTheDocument();
    expect(mocks.db.portariaListarContatos).toHaveBeenLastCalledWith(10, undefined, 100, 0);
    expect(screen.getByText(/Mostrando os 100 contatos/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Carregar mais" }));
    expect(await screen.findByText("Empresa C-129")).toBeInTheDocument();
    expect(mocks.db.portariaListarContatos).toHaveBeenLastCalledWith(10, undefined, 100, 100);
    expect(screen.getByText("Empresa C-000")).toBeInTheDocument();
    expect(within(screen.getByRole("list", { name: "Contatos da triagem" })).getAllByRole("listitem")).toHaveLength(130);
    expect(screen.queryByRole("button", { name: "Carregar mais" })).not.toBeInTheDocument();

    mocks.db.portariaListarContatos.mockClear();
    distribuirMudancas([{ tabela: "portaria_contatos", id: 2000, referencia: null, operacao: "U" }]);
    await waitFor(() => expect(mocks.db.portariaListarContatos).toHaveBeenCalledWith(10, undefined, 100, 100, true));
    expect(mocks.db.portariaListarContatos).toHaveBeenCalledWith(10, undefined, 100, 0, true);
    expect(screen.getByText("Empresa C-129")).toBeInTheDocument();
  });

  it("contatos: mudar a busca volta à primeira página", async () => {
    const user = userEvent.setup();
    mocks.db.portariaListarContatos.mockResolvedValue({ itens: [contato], tem_mais: true });
    renderizar();
    await abrirAba(user, "Contatos (LGPD)");
    await user.click(await screen.findByRole("button", { name: "Carregar mais" }));
    await waitFor(() => expect(mocks.db.portariaListarContatos).toHaveBeenLastCalledWith(10, undefined, 100, 1));
    await user.type(screen.getByLabelText("Buscar contato"), "Maria");
    await waitFor(() => expect(mocks.db.portariaListarContatos).toHaveBeenLastCalledWith(10, "Maria", 100, 0));
  });

  it("trocar de aba com concorrente digitado e não adicionado pergunta antes de descartar", async () => {
    const user = userEvent.setup();
    renderizar();
    await abrirAba(user, "Concorrentes");
    await user.type(await screen.findByLabelText("Nome (opcional)"), "Gráfica Rival");

    await abrirAba(user, "Contatos (LGPD)");
    const dialogo = await screen.findByRole("alertdialog");
    expect(dialogo).toHaveTextContent("Sair sem salvar?");
    await user.click(within(dialogo).getByRole("button", { name: "Continuar editando" }));
    expect(screen.getByRole("tab", { name: "Concorrentes" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByLabelText("Nome (opcional)")).toHaveValue("Gráfica Rival");

    await abrirAba(user, "Contatos (LGPD)");
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Sair sem salvar" }));
    await waitFor(() => expect(screen.getByRole("tab", { name: "Contatos (LGPD)" })).toHaveAttribute("aria-selected", "true"));

    await abrirAba(user, "Concorrentes");
    expect(await screen.findByLabelText("Nome (opcional)")).toHaveValue("");
    expect(mocks.db.portariaAdicionarConcorrente).not.toHaveBeenCalled();
  });

  it("concorrente adicionado deixa o formulário limpo e trocar de aba não pergunta", async () => {
    const user = userEvent.setup();
    renderizar();
    await abrirAba(user, "Concorrentes");
    await user.type(await screen.findByLabelText("CNPJ"), "11.222.333/0001-81");
    await user.click(screen.getByRole("button", { name: "Adicionar" }));
    await waitFor(() => expect(screen.getByLabelText("CNPJ")).toHaveValue(""));
    await abrirAba(user, "Contatos (LGPD)");
    expect(await screen.findByRole("button", { name: "Excluir contato Gráfica Exemplo LTDA (LGPD)" })).toBeInTheDocument();
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });
});

describe("horário comercial", () => {
  it("chave do dia tem prioridade sobre seg_sex e dias úteis diferentes viram chaves próprias", () => {
    const dias = horarioParaDias({ seg_sex: [["08:00", "17:00"]], sex: [["08:00", "12:00"]] });
    expect(dias.seg).toEqual([["08:00", "17:00"]]);
    expect(dias.sex).toEqual([["08:00", "12:00"]]);
    expect(dias.sab).toEqual([]);
    expect(diasParaHorario(dias)).toEqual({
      seg: [["08:00", "17:00"]], ter: [["08:00", "17:00"]], qua: [["08:00", "17:00"]], qui: [["08:00", "17:00"]], sex: [["08:00", "12:00"]],
    });
    expect(validarHorario({ ...dias, dom: [["10:00", "24:00"]] })).toBeNull();
  });
});
