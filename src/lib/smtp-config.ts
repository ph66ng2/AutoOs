/**
 * ╔══════════════════════════════════════════════════════════════╗
 * ║  lib/smtp-config.ts — Serviço de Configuração SMTP          ║
 * ╠══════════════════════════════════════════════════════════════╣
 * ║  Ponte para os comandos Rust de configuração SMTP.          ║
 * ║  Senha no cofre do SO ou, da empresa, cifrada no banco.     ║
 * ║                                                              ║
 * ║  DEPENDE DE:                                                 ║
 * ║  - lib/db.ts (comandos Rust)                                 ║
 * ║  - types/index.ts (SmtpConfig, SmtpConfigInput)             ║
 * ║                                                              ║
 * ║  USADO POR:                                                  ║
 * ║  - pages/Configuracoes.tsx (tela de configurações)         ║
 * ╚══════════════════════════════════════════════════════════════╝
 */
import { db } from "@/lib/db";
import type { SmtpConfigCompleta, SmtpConfigInput } from "@/types";

export const SmtpConfigService = {
  /** Configuração SMTP em uso (sem a senha, apenas has_password), com a origem e o que há na empresa e neste computador. */
  async buscar(): Promise<SmtpConfigCompleta | null> {
    return db.carregarConfigSmtp();
  },

  /** Salva no cofre deste computador (só esta máquina). */
  async salvar(config: SmtpConfigInput): Promise<void> {
    await db.salvarConfigSmtp(config);
  },

  /** Salva na configuração da empresa (todos os computadores); senha em branco mantém a atual. */
  async salvarDaEmpresa(config: SmtpConfigInput): Promise<SmtpConfigCompleta> {
    return db.salvarConfigSmtpEmpresa(config);
  },

  /** "Usar a configuração deste computador para toda a empresa". */
  async promoverDesteComputador(): Promise<SmtpConfigCompleta> {
    return db.promoverConfigSmtpLocal();
  },

  /** "Usar a configuração deste computador nesta máquina" (vale mais que a da empresa aqui). */
  async usarNesteComputador(usar: boolean): Promise<void> {
    await db.definirUsoLocalIntegracao("smtp", usar);
  },
};
