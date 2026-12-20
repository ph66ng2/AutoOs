import { dbAcesso } from "@/lib/db";
import type {
  CodigoPrimeiroAcesso,
  PersonalizacaoPerfilInput,
  PreparoDesbloqueio,
  SecurityAuditEvent,
  SecurityProfile,
  SecurityProfileInput,
  SensitiveAccessStatus,
} from "@/types";

/**
 * Fachada do acesso sensível para as telas. Os comandos ficam em `dbAcesso` (db.ts), que
 * mantém o modo de cada um: com ou sem repetição após o PIN.
 */
export const SensitiveAccessService = {
  async status(): Promise<SensitiveAccessStatus> {
    return dbAcesso.status();
  },

  /** Perfil ativo e PIN deste computador, lidos na hora; bem mais leve que `status()`. */
  async prepararDesbloqueio(): Promise<PreparoDesbloqueio> {
    return dbAcesso.prepararDesbloqueio();
  },

  /** Ping ou reconexão do banco antes do "Entrar" (nunca lança). */
  async aquecerConexao(): Promise<boolean> {
    return dbAcesso.aquecerConexao();
  },

  async configurePin(pin: string, currentPin?: string): Promise<SensitiveAccessStatus> {
    return dbAcesso.configurarPin(pin, currentPin);
  },

  async unlock(pin: string): Promise<SensitiveAccessStatus> {
    return dbAcesso.desbloquear(pin);
  },

  async unlockWithoutPin(): Promise<SensitiveAccessStatus> {
    return dbAcesso.desbloquearSemPin();
  },

  async lock(): Promise<boolean> {
    return dbAcesso.bloquear();
  },

  async setActiveProfile(profileId: number, pin: string, confirmPin?: string): Promise<SensitiveAccessStatus> {
    return dbAcesso.definirPerfilAtivo(profileId, pin, confirmPin);
  },

  async createProfile(input: SecurityProfileInput, pin: string): Promise<SensitiveAccessStatus> {
    return dbAcesso.criarPerfil(input, pin);
  },

  async updateProfile(profileId: number, input: SecurityProfileInput, adminPin: string): Promise<SensitiveAccessStatus> {
    return dbAcesso.atualizarPerfil(profileId, input, adminPin);
  },

  async listProfiles(includeInactive = false): Promise<SecurityProfile[]> {
    return dbAcesso.listarPerfis(includeInactive);
  },

  async deactivateProfile(profileId: number): Promise<SensitiveAccessStatus> {
    return dbAcesso.desativarPerfil(profileId);
  },

  async reactivateProfile(profileId: number): Promise<SensitiveAccessStatus> {
    return dbAcesso.reativarPerfil(profileId);
  },

  async deletarPerfil(profileId: number, adminPin: string, dbPassword: string): Promise<boolean> {
    // Destino vazio: o backend prova a senha só contra o banco ativo do aplicativo.
    return dbAcesso.deletarPerfil(profileId, adminPin, dbPassword);
  },

  async registerAuditExport(params: {
    search?: string;
    outcome?: string;
    profileId?: number;
    exportedCount: number;
  }): Promise<boolean> {
    return dbAcesso.registrarExportacaoAuditoria(params);
  },

  async listAuditEvents(limit = 20): Promise<SecurityAuditEvent[]> {
    return dbAcesso.listarEventosAuditoria(limit);
  },

  /** Cria o perfil sem PIN e devolve o código de primeiro acesso → Rust: criar_perfil_com_codigo */
  async createProfileWithCode(input: SecurityProfileInput, adminPin: string): Promise<CodigoPrimeiroAcesso> {
    return dbAcesso.criarPerfilComCodigo(input, adminPin);
  },

  /** Novo código para outro computador ou PIN esquecido → Rust: gerar_codigo_primeiro_acesso */
  async issueAccessCode(profileId: number, adminPin: string): Promise<CodigoPrimeiroAcesso> {
    return dbAcesso.gerarCodigoPrimeiroAcesso(profileId, adminPin);
  },

  /** Ativa o perfil neste computador com o código e o PIN escolhido → Rust: ativar_perfil_com_codigo */
  async redeemAccessCode(profileId: number, codigo: string, pin: string, confirmPin: string): Promise<SensitiveAccessStatus> {
    return dbAcesso.ativarPerfilComCodigo(profileId, codigo, pin, confirmPin);
  },

  /**
   * Nome, ícone, cor e tema do perfil da sessão → Rust: salvar_personalizacao_perfil.
   * Com `askPin: false` a sessão bloqueada volta como erro em vez de abrir a janela global de PIN:
   * o primeiro acesso cobre a tela inteira e pede o PIN dentro do próprio fluxo.
   */
  async savePersonalization(input: PersonalizacaoPerfilInput, options?: { askPin?: boolean }): Promise<SensitiveAccessStatus> {
    if (options?.askPin === false) return dbAcesso.salvarPersonalizacaoSemPin(input);
    return dbAcesso.salvarPersonalizacao(input);
  },

  /** Só o tema do perfil da sessão (Configurações › Geral) → Rust: salvar_tema_perfil */
  async saveTheme(tema: "light" | "dark" | "system"): Promise<SensitiveAccessStatus> {
    return dbAcesso.salvarTema(tema);
  },

  /** Marca as permissões atuais como apresentadas pelo tour → Rust: registrar_tour_visto */
  async markTourSeen(): Promise<SensitiveAccessStatus> {
    return dbAcesso.registrarTourVisto();
  },

  /** Últimas ações do próprio perfil → Rust: listar_minhas_acoes */
  async listMyActivity(limit = 5): Promise<SecurityAuditEvent[]> {
    return dbAcesso.listarMinhasAcoes(limit);
  },
};
