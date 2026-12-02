import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { TeamAccessManager } from "../TeamAccessManager";
import { cacheDaEquipe, definirSessaoEquipe, invalidarEquipe } from "@/lib/equipe-cache";
import type { SecurityProfile } from "@/types";

const service = vi.hoisted(() => ({ listProfiles: vi.fn(), listAuditEvents: vi.fn(), updateProfile: vi.fn(), issueAccessCode: vi.fn(), deactivateProfile: vi.fn(), reactivateProfile: vi.fn(), createProfileWithCode: vi.fn() }));
vi.mock("@/lib/sensitive-access", () => ({ SensitiveAccessService: service }));
const profiles = [
  { id: 1, nome: "Paulo", role: "ADMIN", permissions: ["MANAGE_PROFILES"], pin_configured: true, pin_required: true, ativo: true },
  { id: 2, nome: "Ivan", role: "TECNICO", permissions: ["STOCK_CONTROL"], pin_configured: false, pin_required: true, ativo: true, onboarding_pendente: true, email_profissional: "ivan@empresa.test", atende_tecnico: true },
  { id: 3, nome: "Maria", role: "ATENDENTE", permissions: [], pin_configured: true, pin_required: true, ativo: false },
];
describe("gestão da equipe", () => {
  beforeEach(() => { vi.resetAllMocks(); service.listProfiles.mockResolvedValue(profiles); });
  it("mostra quem aguarda o primeiro acesso e permite buscar e incluir inativos", async () => {
    const user = userEvent.setup();
    render(<TeamAccessManager activeProfileId={1} onChanged={vi.fn()} />);
    await screen.findByText("Ivan");
    expect(screen.getByText("Aguardando 1º acesso")).toBeInTheDocument();
    expect(screen.queryByText("Maria")).not.toBeInTheDocument();
    await user.click(screen.getByLabelText("Mostrar inativos"));
    expect(screen.getByText("Maria")).toBeInTheDocument();
    await user.type(screen.getByLabelText("Buscar colaborador"), "Ivan");
    expect(screen.queryByText("Maria")).not.toBeInTheDocument();
    expect(screen.getByText("Ivan")).toBeInTheDocument();
  });
  it("exige PIN administrativo e preserva função e permissões ao editar", async () => {
    const user = userEvent.setup(); const changed = vi.fn().mockResolvedValue(undefined);
    render(<TeamAccessManager activeProfileId={1} onChanged={changed} />);
    await screen.findByText("Ivan");
    await user.click(screen.getAllByRole("button", { name: "Editar", exact: true })[1]);
    await user.click(screen.getByRole("button", { name: "Confirmar alteração" }));
    expect(service.updateProfile).not.toHaveBeenCalled();
    await user.type(screen.getByLabelText("Seu PIN de administrador"), "1234");
    await user.click(screen.getByRole("button", { name: "Confirmar alteração" }));
    await waitFor(() => expect(service.updateProfile).toHaveBeenCalledWith(2, { nome: "Ivan", role: "TECNICO", permissions: ["STOCK_CONTROL"], email_profissional: "ivan@empresa.test", atende_tecnico: true }, "1234"));
    expect(changed).toHaveBeenCalledOnce();
  });
  it("editar exige o e-mail profissional e grava a marca de técnico", async () => {
    const user = userEvent.setup();
    service.updateProfile.mockResolvedValue(undefined);
    render(<TeamAccessManager activeProfileId={1} onChanged={vi.fn().mockResolvedValue(undefined)} />);
    await screen.findByText("Paulo");
    expect(screen.getByText("Sem e-mail profissional: edite para completar")).toBeInTheDocument();
    await user.click(screen.getAllByRole("button", { name: "Editar", exact: true })[0]);
    await user.type(screen.getByLabelText("Seu PIN de administrador"), "1234");
    await user.click(screen.getByRole("button", { name: "Confirmar alteração" }));
    expect(await screen.findByText("Informe o e-mail profissional.")).toBeInTheDocument();
    expect(service.updateProfile).not.toHaveBeenCalled();
    await user.type(screen.getByLabelText("E-mail profissional"), "paulo@empresa.test");
    await user.click(screen.getByLabelText(/Faz atendimento técnico/));
    await user.click(screen.getByRole("button", { name: "Confirmar alteração" }));
    await waitFor(() => expect(service.updateProfile).toHaveBeenCalledWith(
      1,
      expect.objectContaining({ email_profissional: "paulo@empresa.test", atende_tecnico: true }),
      "1234",
    ));
  });
  it("sem a trava 0.5.6, reativa perfil sem permissões", async () => {
    const user = userEvent.setup();
    service.reactivateProfile.mockResolvedValue(undefined);
    render(<TeamAccessManager activeProfileId={1} onChanged={vi.fn().mockResolvedValue(undefined)} />);
    await screen.findByText("Ivan");
    await user.click(screen.getByLabelText("Mostrar inativos"));
    await user.click(screen.getByRole("button", { name: "Reativar" }));
    await user.click(screen.getByRole("button", { name: "Confirmar alteração" }));
    await waitFor(() => expect(service.reactivateProfile).toHaveBeenCalled());
    expect(screen.queryByText(/0\.5\.6/)).not.toBeInTheDocument();
  });
  it("cancelar desativação não altera o acesso", async () => {
    const user = userEvent.setup(); render(<TeamAccessManager activeProfileId={1} onChanged={vi.fn()} />);
    await screen.findByText("Ivan");
    await user.click(screen.getAllByRole("button", { name: "Desativar", exact: true })[1]);
    await user.click(screen.getByRole("button", { name: "Cancelar" }));
    expect(service.deactivateProfile).not.toHaveBeenCalled();
  });
  it("gera novo código só com o PIN do administrador e mostra o código", async () => {
    const user = userEvent.setup();
    service.issueAccessCode.mockResolvedValue({ profile_id: 2, nome: "Ivan", codigo: "ABC-234", expira_em: "2026-10-19T12:00:00Z" });
    render(<TeamAccessManager activeProfileId={1} onChanged={vi.fn()} />);
    await screen.findByText("Ivan");
    await user.click(screen.getAllByRole("button", { name: "Novo código", exact: true })[1]);
    await user.click(screen.getByRole("button", { name: "Gerar código" }));
    expect(service.issueAccessCode).not.toHaveBeenCalled();
    await user.type(screen.getByLabelText("Seu PIN de administrador"), "1234");
    await user.click(screen.getByRole("button", { name: "Gerar código" }));
    await waitFor(() => expect(service.issueAccessCode).toHaveBeenCalledWith(2, "1234"));
    expect(await screen.findByText("ABC-234")).toBeInTheDocument();
  });

  it("o cadastro de perfil rola no corpo do diálogo", async () => {
    const user = userEvent.setup();
    render(<TeamAccessManager activeProfileId={1} onChanged={vi.fn()} />);
    await screen.findByText("Ivan");
    await user.click(screen.getByRole("button", { name: /Novo perfil/ }));
    expect(screen.getByRole("dialog").querySelector("[data-slot=dialog-body]")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Continuar" })).toBeInTheDocument();
  });

  it("não fecha o cadastro de perfil enquanto a criação está em andamento", async () => {
    const user = userEvent.setup();
    let concluir!: (valor: { profile_id: number; nome: string; codigo: string; expira_em: string }) => void;
    service.createProfileWithCode.mockReturnValue(new Promise((resolve) => { concluir = resolve; }));
    render(<TeamAccessManager activeProfileId={1} onChanged={vi.fn().mockResolvedValue(undefined)} />);
    await screen.findByText("Ivan");
    await user.click(screen.getByRole("button", { name: /Novo perfil/ }));
    await user.type(screen.getByLabelText("Nome provisório"), "Nova pessoa");
    await user.type(screen.getByLabelText("E-mail profissional"), "nova@empresa.test");
    await user.click(screen.getByRole("button", { name: "Continuar" }));
    await user.click(screen.getByRole("button", { name: "Continuar" }));
    await user.type(screen.getByLabelText("Seu PIN de administrador"), "1234");
    await user.click(screen.getByRole("button", { name: "Criar e gerar código" }));
    expect(await screen.findByRole("button", { name: "Criando..." })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Close" }));
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    expect(screen.getByText("Criando...")).toBeInTheDocument();
    concluir({ profile_id: 9, nome: "Nova pessoa", codigo: "AAA-111", expira_em: "2026-12-01T00:00:00Z" });
    expect(await screen.findByText("AAA-111")).toBeInTheDocument();
  });
});


describe("abertura da equipe com dados da sessão", () => {
  const sessao = "[1,10]";
  const ativos = profiles.filter((perfil) => perfil.ativo) as SecurityProfile[];
  const props = { sessao, perfisIniciais: ativos, activeProfileId: 1, onChanged: vi.fn() };

  beforeEach(() => {
    vi.resetAllMocks();
    definirSessaoEquipe(sessao);
    service.listAuditEvents.mockResolvedValue([]);
  });
  afterEach(() => definirSessaoEquipe(null));

  it("mostra os ativos imediatamente e guarda a lista completa e a auditoria para a próxima visita", async () => {
    let concluir!: (lista: typeof profiles) => void;
    service.listProfiles.mockImplementationOnce(() => new Promise((resolve) => { concluir = resolve; }));
    service.listAuditEvents.mockResolvedValueOnce([{ id: 1, event_type: "Evento de teste", success: true }]);
    const primeira = render(<TeamAccessManager {...props} />);
    expect(screen.getByText("Ivan")).toBeInTheDocument();
    expect(screen.queryByLabelText("Carregando equipe")).not.toBeInTheDocument();
    await act(async () => concluir([profiles[0], { ...profiles[1], nome: "Ivo" }, profiles[2]]));
    expect(screen.getByText("Ivo")).toBeInTheDocument();
    expect(screen.getByText("Evento de teste")).toBeInTheDocument();
    primeira.unmount();

    service.listProfiles.mockReturnValueOnce(new Promise(() => {}));
    service.listAuditEvents.mockReturnValueOnce(new Promise(() => {}));
    render(<TeamAccessManager {...props} />);
    expect(screen.getByText("Ivo")).toBeInTheDocument();
    expect(screen.getByText("Evento de teste")).toBeInTheDocument();
    await userEvent.click(screen.getByLabelText("Mostrar inativos"));
    expect(screen.getByText("Maria")).toBeInTheDocument();
    expect(service.listProfiles).toHaveBeenCalledTimes(2);
  });

  it("descarta respostas anteriores à invalidação e respostas após desmontar", async () => {
    let antiga!: (lista: typeof profiles) => void;
    let tardia!: (lista: typeof profiles) => void;
    service.listProfiles
      .mockImplementationOnce(() => new Promise((resolve) => { antiga = resolve; }))
      .mockResolvedValueOnce([profiles[0]])
      .mockImplementationOnce(() => new Promise((resolve) => { tardia = resolve; }));
    const primeira = render(<TeamAccessManager {...props} />);
    const cache = cacheDaEquipe(sessao);
    await act(async () => { await invalidarEquipe(cache); });
    await act(async () => antiga(profiles));
    expect(screen.queryByText("Ivan")).not.toBeInTheDocument();
    expect(cache?.perfis).toEqual([profiles[0]]);
    primeira.unmount();

    const segunda = render(<TeamAccessManager {...props} />);
    segunda.unmount();
    await act(async () => tardia(profiles));
    expect(cache?.perfis).toEqual([profiles[0]]);
  });

  it("invalida a lista ao vivo sem tirar o catálogo da tela até o usuário pedir a lista completa", async () => {
    service.listProfiles.mockResolvedValue(profiles);
    render(<TeamAccessManager {...props} />);
    await screen.findByRole("button", { name: /Novo perfil/ });
    await userEvent.click(screen.getByLabelText("Mostrar inativos"));
    expect(screen.getByText("Maria")).toBeInTheDocument();

    await act(async () => { await invalidarEquipe(cacheDaEquipe(sessao), true); });
    expect(screen.getByText("Ivan")).toBeInTheDocument();
    expect(screen.getByText("Maria")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Novo perfil/ })).toBeInTheDocument();
    expect(service.listProfiles).toHaveBeenCalledOnce();
    expect(service.listAuditEvents).toHaveBeenCalledOnce();

    await userEvent.click(screen.getByRole("button", { name: "Atualizar lista completa" }));
    expect(await screen.findByText("Maria")).toBeInTheDocument();
    expect(service.listProfiles).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole("button", { name: "Atualizar lista completa" })).not.toBeInTheDocument();
  });

  it("mantém o formulário de novo perfil aberto durante invalidação ao vivo", async () => {
    const user = userEvent.setup();
    render(<TeamAccessManager {...props} />);
    await screen.findByRole("button", { name: /Novo perfil/ });
    await user.click(screen.getByRole("button", { name: /Novo perfil/ }));
    await user.type(screen.getByLabelText("Nome provisório"), "Nova pessoa");
    await user.type(screen.getByLabelText("E-mail profissional"), "nova@empresa.test");

    await act(async () => { await invalidarEquipe(cacheDaEquipe(sessao), true); });

    expect(screen.getByRole("dialog")).toBeInTheDocument();
    expect(screen.getByLabelText("Nome provisório")).toHaveValue("Nova pessoa");
    expect(screen.getByLabelText("E-mail profissional")).toHaveValue("nova@empresa.test");
  });

  it("preserva o código gerado no diálogo durante invalidação ao vivo", async () => {
    const user = userEvent.setup();
    service.createProfileWithCode.mockResolvedValue({
      profile_id: 9, nome: "Nova pessoa", codigo: "AAA-111", expira_em: "2026-12-01T00:00:00Z",
    });
    render(<TeamAccessManager {...props} />);
    await screen.findByRole("button", { name: /Novo perfil/ });
    await user.click(screen.getByRole("button", { name: /Novo perfil/ }));
    await user.type(screen.getByLabelText("Nome provisório"), "Nova pessoa");
    await user.type(screen.getByLabelText("E-mail profissional"), "nova@empresa.test");
    await user.click(screen.getByRole("button", { name: "Continuar" }));
    await user.click(screen.getByRole("button", { name: "Continuar" }));
    await user.type(screen.getByLabelText("Seu PIN de administrador"), "1234");
    await user.click(screen.getByRole("button", { name: "Criar e gerar código" }));
    expect(await screen.findByText("AAA-111")).toBeInTheDocument();

    await act(async () => { await invalidarEquipe(cacheDaEquipe(sessao), true); });

    expect(screen.getByRole("dialog")).toBeInTheDocument();
    expect(screen.getByText("AAA-111")).toBeInTheDocument();
  });

  it("preserva o código se a lista falhar após criar e mostra o erro ao fechar", async () => {
    const user = userEvent.setup();
    service.createProfileWithCode.mockResolvedValue({
      profile_id: 9, nome: "Nova pessoa", codigo: "BBB-222", expira_em: "2026-12-01T00:00:00Z",
    });
    service.listProfiles.mockResolvedValueOnce(profiles).mockRejectedValueOnce(new Error("falha na recarga"));
    render(<TeamAccessManager {...props} />);
    await screen.findByRole("button", { name: /Novo perfil/ });
    await user.click(screen.getByRole("button", { name: /Novo perfil/ }));
    await user.type(screen.getByLabelText("Nome provisório"), "Nova pessoa");
    await user.type(screen.getByLabelText("E-mail profissional"), "nova@empresa.test");
    await user.click(screen.getByRole("button", { name: "Continuar" }));
    await user.click(screen.getByRole("button", { name: "Continuar" }));
    await user.type(screen.getByLabelText("Seu PIN de administrador"), "1234");
    await user.click(screen.getByRole("button", { name: "Criar e gerar código" }));

    expect(await screen.findByText("BBB-222")).toBeInTheDocument();
    await waitFor(() => expect(service.listProfiles).toHaveBeenCalledTimes(2));
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    expect(screen.getByText("BBB-222")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Close" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Não foi possível carregar a equipe");
  });

  it("invalida o cache ao desativar um perfil e mantém a lista durante a recarga", async () => {
    const user = userEvent.setup();
    let concluir!: (lista: typeof profiles) => void;
    service.listProfiles.mockResolvedValueOnce(profiles)
      .mockImplementationOnce(() => new Promise((resolve) => { concluir = resolve; }));
    render(<TeamAccessManager {...props} />);
    await screen.findByRole("button", { name: /Novo perfil/ });
    await user.click(screen.getAllByRole("button", { name: "Desativar", exact: true })[1]);
    await user.click(screen.getByRole("button", { name: "Confirmar alteração" }));
    expect(cacheDaEquipe(sessao)?.perfis).toBeUndefined();
    expect(screen.getByText("Ivan")).toBeInTheDocument();
    await act(async () => concluir([profiles[0], { ...profiles[1], ativo: false }, profiles[2]]));
    expect(screen.queryByText("Ivan")).not.toBeInTheDocument();
    expect(cacheDaEquipe(sessao)?.perfis?.[1].ativo).toBe(false);
    expect(props.onChanged).toHaveBeenCalledOnce();
  });
});
