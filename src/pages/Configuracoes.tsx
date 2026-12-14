/**
 * ╔══════════════════════════════════════════════════════════════╗
 * ║  Configuracoes.tsx — Página de Configurações do Sistema      ║
 * ╠══════════════════════════════════════════════════════════════╣
 * ║  Permite configurar integrações e parâmetros do sistema.    ║
 * ║  Atualmente implementado: Configuração SMTP para envio de   ║
 * ║  emails (orçamentos e notificações).                         ║
 * ║                                                              ║
 * ║  FUNCIONALIDADES:                                            ║
 * ║  - Formulário de configuração SMTP (host, porta, usuário)   ║
 * ║  - Armazenamento seguro de senha via keyring do SO          ║
 * ║  - Indicador de senha já configurada (has_password)         ║
 * ║                                                              ║
 * ║  DEPENDE DE:                                                 ║
 * ║  - lib/smtp-config.ts (buscar/salvar config)                ║
 * ║  - types/index.ts (SmtpConfig, SmtpConfigInput)             ║
 * ║  - react-hook-form (formulário)                              ║
 * ║                                                              ║
 * ║  USADO POR: App.tsx (rota /configuracoes)                   ║
 * ╚══════════════════════════════════════════════════════════════╝
 */
import { useCallback, useEffect, useState } from "react";
import { useLocation } from "react-router-dom";
import { useForm, useWatch } from "react-hook-form";
import { EscopoAvisoAoSair, useAvisoAoSair } from "@/hooks/useAvisoAoSair";
import { useEscSai } from "@/hooks/useEscSai";
import { toast } from "sonner";
import { TabsContent, Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { db } from "@/lib/db";
import { SmtpConfigService } from "@/lib/smtp-config";
import { atualizarSmtpAposConflito } from "@/lib/smtp-conflito";
import { WhatsappConfigService } from "@/lib/whatsapp-config";
import { PhotoTunnelConfigService } from "@/lib/photo-tunnel-config";
import { SensitiveAccessService } from "@/lib/sensitive-access";
import { useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import { ConfiguracoesTabGeral } from "@/pages/configuracoes/ConfiguracoesTabGeral";
import { ConfiguracoesTabInfra } from "@/pages/configuracoes/ConfiguracoesTabInfra";
import { ConfiguracoesTabIntegracoes } from "@/pages/configuracoes/ConfiguracoesTabIntegracoes";
import { ConfiguracoesTabObservabilidade } from "@/pages/configuracoes/ConfiguracoesTabObservabilidade";
import { ConfiguracoesTabPortal } from "@/pages/configuracoes/ConfiguracoesTabPortal";
import { ConfiguracoesTabSeguranca } from "@/pages/configuracoes/ConfiguracoesTabSeguranca";
import { SMTP_DEFAULTS, type DestinoSmtp, type SmtpFormValues, type WhatsappFormValues } from "@/pages/configuracoes/configuracoes-shared";
import { detectRestoreMode } from "@/pages/configuracoes/detect-restore-mode";
import { ABAS_CONFIGURACOES, abasConfiguracoes, type AbaConfiguracoesId } from "@/pages/configuracoes/abas";
import { PageHeader } from "@/components/PageHeader";
import { Button } from "@/components/ui/button";
import { Lock } from "lucide-react";
import { CarregandoSkeleton, SkeletonFormulario } from "@/components/ui/skeleton";
import {
  SENSITIVE_PERMISSIONS,
  type SensitivePermission,
  type DatabaseSchemaStatus,
  type LocalSupportBundleResult,
  type LocalSupportStatus,
  type PostgresBackupToolsStatus,
  type SecurityAuditEvent,
  type SecurityProfile,
  type SmtpConfig,
  type SmtpConfigCompleta,
  type SmtpConfigInput,
  type WhatsappConfigInput,
} from "@/types";

export default function Configuracoes() {
  const { status: accessStatus, refreshStatus, hasPermission, ensureSensitiveAccess, connectionUnavailable } = useSensitiveAccess();
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [hasPassword, setHasPassword] = useState(false);
  const [smtpSalvo, setSmtpSalvo] = useState(SMTP_DEFAULTS);
  // Resposta completa do SMTP: em uso (resumo), da empresa e deste computador, com a origem.
  const [smtpCompleta, setSmtpCompleta] = useState<SmtpConfigCompleta | null>(null);
  const [smtpDestino, setSmtpDestino] = useState<DestinoSmtp>("computador");
  const [smtpOcupado, setSmtpOcupado] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const [smtpEditUnlocked, setSmtpEditUnlocked] = useState(false);
  const [whatsappLoading, setWhatsappLoading] = useState(true);
  const [savingWhatsapp, setSavingWhatsapp] = useState(false);
  const [whatsappHasToken, setWhatsappHasToken] = useState(false);
  const [whatsappStatus, setWhatsappStatus] = useState<string | null>(null);
  const [photoTunnelLoading, setPhotoTunnelLoading] = useState(true);
  const [savingPhotoTunnel, setSavingPhotoTunnel] = useState(false);
  const [photoTunnelHasToken, setPhotoTunnelHasToken] = useState(false);
  const [photoTunnelEnvOverride, setPhotoTunnelEnvOverride] = useState(false);
  const [photoTunnelStatus, setPhotoTunnelStatus] = useState<string | null>(null);
  const [photoTunnelToken, setPhotoTunnelToken] = useState("");
  const [photoTunnelPublicHost, setPhotoTunnelPublicHost] = useState("fotos.bmitag.com.br");
  const [securityFeedback, setSecurityFeedback] = useState<{ message: string; variant: "error" | "info" | "success" } | null>(null);
  const securityMessage = securityFeedback?.message ?? null;
  const setSecurityMessage = useCallback((message: string | null, variant: "error" | "info" | "success" = "error") => {
    setSecurityFeedback(message ? { message, variant } : null);
  }, []);
  const [securityAdminUnlocked, setSecurityAdminUnlocked] = useState(false);
  const canConfigureSmtp = hasPermission(SENSITIVE_PERMISSIONS.COMMUNICATION_SETTINGS);
  const canConfigureWhatsapp = hasPermission(SENSITIVE_PERMISSIONS.COMMUNICATION_SETTINGS);
  const canManagePortal = hasPermission(SENSITIVE_PERMISSIONS.MANAGE_STATUS_LINKS) || canConfigureSmtp;
  const canManageProfiles = hasPermission(SENSITIVE_PERMISSIONS.MANAGE_PROFILES);
  const canConfigurePhotoTunnel = canConfigureSmtp;
  const abas = abasConfiguracoes({
    smtp: canConfigureSmtp,
    whatsapp: canConfigureWhatsapp,
    portal: canManagePortal,
    admin: canManageProfiles,
  });
  const [tab, setTab] = useState<string>(abas.inicial);
  // Sessão bloqueada: o backend devolve permissões vazias, então quem tem acesso às abas da
  // empresa precisa de um jeito de pedir o PIN daqui (a rota não pede mais, a Geral é de todos).
  const podeDesbloquear = Boolean(accessStatus?.pin_configured && !accessStatus.unlocked);
  const [auditEvents, setAuditEvents] = useState<SecurityAuditEvent[]>([]);
  const [profilesCatalog, setProfilesCatalog] = useState<SecurityProfile[]>([]);
  const [securityBusy, setSecurityBusy] = useState(false);
  const [inactivityLockEnabled, setInactivityLockEnabled] = useState(false);
  const [managedProfileId, setManagedProfileId] = useState<number | null>(null);
  const [deleteDialogOpen, setDeleteDialogOpen] = useState(false);
  const [auditSearch, setAuditSearch] = useState("");
  const [auditOutcomeFilter, setAuditOutcomeFilter] = useState("ALL");
  const [auditProfileFilter, setAuditProfileFilter] = useState("ALL");
  const [schemaStatus, setSchemaStatus] = useState<DatabaseSchemaStatus | null>(null);
  const [schemaLoading, setSchemaLoading] = useState(false);
  const [schemaError, setSchemaError] = useState<string | null>(null);
  const [backupToolsStatus, setBackupToolsStatus] = useState<PostgresBackupToolsStatus | null>(null);
  const [backupLoading, setBackupLoading] = useState(false);
  const [backupBusy, setBackupBusy] = useState(false);
  const [backupError, setBackupError] = useState<string | null>(null);
  const [backupMessage, setBackupMessage] = useState<string | null>(null);
  const [restoreFilePath, setRestoreFilePath] = useState("");
  const [restoreConfirmText, setRestoreConfirmText] = useState("");
  const [restoreBusy, setRestoreBusy] = useState(false);
  const [restoreError, setRestoreError] = useState<string | null>(null);
  const [restoreMessage, setRestoreMessage] = useState<string | null>(null);
  const [supportStatus, setSupportStatus] = useState<LocalSupportStatus | null>(null);
  const [supportLoading, setSupportLoading] = useState(false);
  const [supportBusy, setSupportBusy] = useState(false);
  const [supportError, setSupportError] = useState<string | null>(null);
  const [supportMessage, setSupportMessage] = useState<string | null>(null);

  const restoreMode = detectRestoreMode(restoreFilePath);
  const restoreReady = restoreMode === "pg_restore"
    ? !!backupToolsStatus?.pg_restore_available
    : restoreMode === "psql"
      ? !!backupToolsStatus?.psql_available
      : false;
  const managedProfile = profilesCatalog.find((profile) => profile.id === managedProfileId)
    ?? accessStatus?.profiles.find((profile) => profile.id === managedProfileId)
    ?? null;
  const auditProfileOptions = Array.from(new Map(
    auditEvents
      .filter((event) => event.profile_id && event.profile_name)
      .map((event) => [String(event.profile_id), event.profile_name as string])
  ).entries());
  const filteredAuditEvents = auditEvents.filter((event) => {
    const search = auditSearch.trim().toLowerCase();
    const matchesSearch = !search || [event.event_type, event.profile_name, event.details]
      .filter(Boolean)
      .some((value) => String(value).toLowerCase().includes(search));
    const matchesOutcome = auditOutcomeFilter === "ALL"
      || (auditOutcomeFilter === "SUCCESS" && event.success)
      || (auditOutcomeFilter === "FAILED" && !event.success);
    const matchesProfile = auditProfileFilter === "ALL"
      || String(event.profile_id ?? "") === auditProfileFilter;

    return matchesSearch && matchesOutcome && matchesProfile;
  });

  const { register, handleSubmit, reset: resetSmtp, control } = useForm<SmtpFormValues>({
    defaultValues: {
      ...SMTP_DEFAULTS,
      password: "",
    },
  });

  const {
    register: registerWhatsapp,
    handleSubmit: handleSubmitWhatsapp,
    setValue: setWhatsappValue,
    watch: watchWhatsapp,
    reset: resetWhatsapp,
  } = useForm<WhatsappFormValues>({
    defaultValues: {
      provider: "EVOLUTION",
      api_url: "",
      token: "",
    },
  });
  const [whatsappSalvo, setWhatsappSalvo] = useState({ provider: "EVOLUTION", api_url: "" });

  // O que foi digitado nos cartões de Integrações e ainda não foi salvo. SMTP só conta com a
  // edição liberada (Editar recarrega o salvo); WhatsApp e túnel ficam guardados até salvar.
  const smtpAtual = useWatch({ control });
  const smtpSujo = smtpEditUnlocked && (
    (["host", "username", "from_name", "from_email"] as const).some((campo) => (smtpAtual[campo] ?? "").trim() !== smtpSalvo[campo].trim())
    || Number(smtpAtual.port) !== Number(smtpSalvo.port)
    || Boolean(smtpAtual.use_tls) !== smtpSalvo.use_tls
    || (smtpAtual.password ?? "").trim() !== ""
  );
  const whatsappSujo = (watchWhatsapp("api_url") ?? "").trim() !== whatsappSalvo.api_url.trim()
    || (watchWhatsapp("token") ?? "").trim() !== "";
  const fotosSujo = photoTunnelToken.trim() !== "";
  // Um só aviso para a página: os cartões com "Salvar" próprio (mensagens prontas, Slack, contato
  // do portal, garantia) informam o seu pelo escopo. Menu, Ctrl+K, voltar e trocar de aba perguntam.
  const avisoAoSair = useAvisoAoSair(smtpSujo || whatsappSujo || fotosSujo);
  // Sair da aba descarta o que não foi salvo nas Integrações (os cartões de dentro desmontam e
  // perdem o seu; a aba recomeça com as edições fechadas): ao voltar, tudo mostra o que está salvo.
  const [integracoesDescartadas, setIntegracoesDescartadas] = useState(0);
  function trocarDeAba(proxima: string) {
    avisoAoSair.sairComAviso(() => {
      setStatus(null);
      setIntegracoesDescartadas((vezes) => vezes + 1);
      resetSmtp({ ...smtpSalvo, password: "" });
      setSmtpEditUnlocked(false);
      resetWhatsapp({ ...whatsappSalvo, token: "" });
      setPhotoTunnelToken("");
      setTab(proxima);
      setSecurityMessage(null);
    });
  }
  // Esc com algum cartão pela metade sai dele como trocar de aba: pergunta e, em "Sair sem
  // salvar", descarta tudo e volta à aba inicial. Sem nada pela metade, o Esc não faz nada.
  useEscSai(avisoAoSair.algoNaoSalvo, () => trocarDeAba(abas.inicial));

  async function loadAuditEvents() {
    if (!canManageProfiles) {
      setAuditEvents([]);
      return;
    }

    try {
      const events = await SensitiveAccessService.listAuditEvents(100);
      setAuditEvents(events);
    } catch (error: any) {
      setSecurityMessage(error?.message || error?.toString() || "Falha ao carregar a auditoria de segurança.");
    }
  }

  async function loadProfilesCatalog() {
    if (!canManageProfiles) {
      setProfilesCatalog([]);
      return;
    }

    try {
      const profiles = await SensitiveAccessService.listProfiles(true);
      setProfilesCatalog(profiles);
    } catch (error: any) {
      setSecurityMessage(error?.message || error?.toString() || "Falha ao carregar os perfis de segurança.");
    }
  }

  async function loadSchemaStatus() {
    setSchemaLoading(true);
    setSchemaError(null);
    try {
      const nextStatus = await db.obterStatusSchemaBanco();
      setSchemaStatus(nextStatus);
    } catch (error: any) {
      setSchemaError(error?.message || error?.toString() || "Falha ao consultar a versão do schema do banco.");
    } finally {
      setSchemaLoading(false);
    }
  }

  async function loadBackupToolsStatus() {
    if (!canManageProfiles) {
      setBackupToolsStatus(null);
      setBackupError(null);
      return;
    }

    setBackupLoading(true);
    setBackupError(null);
    try {
      const nextStatus = await db.obterStatusFerramentasBackupPostgres();
      setBackupToolsStatus(nextStatus);
    } catch (error: any) {
      setBackupToolsStatus(null);
      setBackupError(error?.message || error?.toString() || "Falha ao validar as ferramentas de backup.");
    } finally {
      setBackupLoading(false);
    }
  }

  async function loadSupportStatus() {
    if (!canManageProfiles) {
      setSupportStatus(null);
      setSupportError(null);
      return;
    }

    setSupportLoading(true);
    setSupportError(null);
    try {
      const nextStatus = await db.obterDiagnosticoSuporteLocal();
      setSupportStatus(nextStatus);
    } catch (error: any) {
      setSupportStatus(null);
      setSupportError(error?.message || error?.toString() || "Falha ao montar o diagnóstico local de suporte.");
    } finally {
      setSupportLoading(false);
    }
  }

  async function loadInactivityConfig() {
    try {
      const config = await db.verificarConfigInatividade();
      setInactivityLockEnabled(config.inactivity_lock_enabled);
    } catch (error: any) {
      setSecurityMessage(error?.message || error?.toString() || "Falha ao carregar configuração de inatividade.");
    }
  }

  useEffect(() => {
    if (tab !== "smtp") return;
    setStatus(null);
    let vigente = true;
    async function loadConfig() {
      if (!canConfigureSmtp) {
        setLoading(false);
        return;
      }

      setLoading(true);

      try {
        const config = await SmtpConfigService.buscar();
        if (!vigente) return;
        aplicarSmtp(config);
      } catch (error) {
        if (!vigente) return;
        console.error("Erro ao carregar config SMTP:", error);
        aplicarSmtp(null);
      } finally {
        if (vigente) setLoading(false);
      }
    }

    void loadConfig();
    return () => { vigente = false; };
  }, [tab, canConfigureSmtp, resetSmtp, accessStatus?.active_profile_id]);

  useEffect(() => {
    if (tab !== "smtp") return;
    let vigente = true;
    async function loadWhatsappConfig() {
      if (!canConfigureWhatsapp) {
        setWhatsappLoading(false);
        return;
      }

      setWhatsappLoading(true);

      try {
        const config = await WhatsappConfigService.buscar();
        if (!vigente) return;
        if (config) {
          setWhatsappValue("provider", config.provider);
          setWhatsappValue("api_url", config.api_url);
          setWhatsappSalvo({ provider: config.provider, api_url: config.api_url });
          setWhatsappHasToken(!!config.has_token);
        }
      } catch (error) {
        if (!vigente) return;
        console.error("Erro ao carregar config WhatsApp:", error);
      } finally {
        if (vigente) setWhatsappLoading(false);
      }
    }

    void loadWhatsappConfig();
    return () => { vigente = false; };
  }, [tab, canConfigureWhatsapp, setWhatsappValue, accessStatus?.active_profile_id]);

  useEffect(() => {
    if (tab !== "smtp") return;
    let vigente = true;
    async function loadPhotoTunnelConfig() {
      if (!canConfigurePhotoTunnel) {
        setPhotoTunnelLoading(false);
        return;
      }

      setPhotoTunnelLoading(true);

      try {
        const config = await PhotoTunnelConfigService.buscar();
        if (!vigente) return;
        setPhotoTunnelHasToken(!!config?.has_token);
        setPhotoTunnelEnvOverride(!!config?.env_override);
        setPhotoTunnelPublicHost(config?.public_host || "fotos.bmitag.com.br");
        setPhotoTunnelToken("");
      } catch (error) {
        if (!vigente) return;
        console.error("Erro ao carregar config do tunel de fotos:", error);
        setPhotoTunnelHasToken(false);
        setPhotoTunnelEnvOverride(false);
      } finally {
        if (vigente) setPhotoTunnelLoading(false);
      }
    }

    void loadPhotoTunnelConfig();
    return () => { vigente = false; };
  }, [tab, canConfigurePhotoTunnel, accessStatus?.active_profile_id]);

  // Aba pedida no endereço (/configuracoes?aba=portal), se o perfil puder vê-la.
  const location = useLocation();
  const abaPedida = new URLSearchParams(location.search).get("aba") as AbaConfiguracoesId | null;
  const abaPermitida = (aba: AbaConfiguracoesId | null) =>
    aba !== null && ABAS_CONFIGURACOES.includes(aba) &&
    (aba === "geral" || (aba === "smtp" ? abas.integracoes : aba === "portal" ? abas.portal : canManageProfiles));

  useEffect(() => {
    if (abaPermitida(abaPedida)) {
      setTab(abaPedida!);
      return;
    }
    setTab((atual) => (abaPermitida(atual as AbaConfiguracoesId) ? atual : abas.inicial));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [abaPedida, abas.integracoes, abas.portal, abas.inicial, canManageProfiles]);

  useEffect(() => {
    if (!accessStatus?.profiles.length) {
      setManagedProfileId(null);
      return;
    }

    setManagedProfileId((current) => {
      if (current && accessStatus.profiles.some((profile) => profile.id === current)) {
        return current;
      }

      return accessStatus.active_profile_id ?? accessStatus.profiles[0].id;
    });
  }, [accessStatus]);

  useEffect(() => {
    if (!managedProfile) {
      return;
    }

    setSecurityMessage(null);
  }, [managedProfile?.id, setSecurityMessage]);

  useEffect(() => {
    if (tab === "observabilidade" || tab === "seguranca") void loadAuditEvents();
  }, [tab, canManageProfiles, accessStatus?.active_profile_id]);

  useEffect(() => {
    setStatus(null);
  }, [tab, accessStatus?.active_profile_id]);

  useEffect(() => {
    if (tab === "seguranca") void loadProfilesCatalog();
  }, [tab, canManageProfiles, accessStatus?.active_profile_id]);

  useEffect(() => {
    if (!canManageProfiles) {
      return;
    }

    if (tab === "infra") void loadSchemaStatus();
  }, [tab, canManageProfiles]);

  useEffect(() => {
    if (tab === "infra") void loadBackupToolsStatus();
  }, [tab, canManageProfiles, accessStatus?.active_profile_id]);

  useEffect(() => {
    if (tab === "observabilidade") void loadSupportStatus();
  }, [tab, canManageProfiles, accessStatus?.active_profile_id]);

  useEffect(() => {
    if (!canManageProfiles) {
      return;
    }

    if (tab === "seguranca") void loadInactivityConfig();
  }, [tab, canManageProfiles, accessStatus?.active_profile_id]);

  /** Só os campos do formulário (a resposta traz também origem e has_password). */
  function valoresSmtp(config: SmtpConfig | null | undefined): typeof SMTP_DEFAULTS {
    if (!config) return SMTP_DEFAULTS;
    const { host, port, username, from_name, from_email, use_tls } = config;
    return { host, port, username, from_name, from_email, use_tls };
  }

  /** Valores de partida do formulário para o destino: o que já existe lá, senão o que está em uso. */
  function baseDoDestino(config: SmtpConfigCompleta | null, destino: DestinoSmtp) {
    const doDestino = destino === "empresa" ? config?.empresa : config?.computador;
    return { valores: valoresSmtp(doDestino ?? config), senha: Boolean(doDestino?.has_password) };
  }

  function aplicarSmtp(config: SmtpConfigCompleta | null) {
    setStatus(null);
    setSmtpCompleta(config);
    setHasPassword(Boolean(config?.has_password));
    const valores = valoresSmtp(config);
    setSmtpSalvo(valores);
    resetSmtp({ ...valores, password: "" });
  }

  const smtpEmUso = valoresSmtp(smtpCompleta);
  const senhaNoDestino = baseDoDestino(smtpCompleta, smtpDestino).senha;

  async function onPromoverSmtp() {
    setSmtpOcupado(true);
    setStatus(null);
    try {
      aplicarSmtp(await SmtpConfigService.promoverDesteComputador(smtpCompleta?.detalhes_origem?.empresa_atualizado_em ?? null));
      setStatus("A configuração SMTP deste computador agora vale para toda a empresa.");
    } catch (error: any) {
      const msg = typeof error === "string" ? error : (error?.message || "Falha ao levar a configuração para a empresa.");
      if (msg.includes("Conflito de concorrência")) {
        setStatus(await atualizarSmtpAposConflito(SmtpConfigService.buscar, aplicarSmtp, msg));
      } else {
        setStatus(msg);
      }
    } finally {
      setSmtpOcupado(false);
    }
  }

  async function onSubmit(values: SmtpFormValues) {
    if (!smtpEditUnlocked) {
      setStatus("Libere a edição com PIN de administrador para alterar a configuração SMTP.");
      return;
    }

    setSaving(true);
    setStatus(null);
    try {
      const valores = {
        host: values.host.trim(),
        port: Number(values.port),
        username: values.username.trim(),
        from_name: values.from_name.trim(),
        from_email: values.from_email.trim(),
        use_tls: values.use_tls,
      };
      const payload: SmtpConfigInput = { ...valores, password: values.password.trim() || undefined, empresa_atualizado_em: smtpCompleta?.detalhes_origem?.empresa_atualizado_em ?? null };

      if (smtpDestino === "empresa") {
        aplicarSmtp(await SmtpConfigService.salvarDaEmpresa(payload));
        setStatus("Configuração SMTP da empresa salva. Todos os computadores passam a usá-la.");
      } else {
        await SmtpConfigService.salvar(payload);
        const atualizada = await SmtpConfigService.buscar().catch(() => null);
        if (atualizada) {
          aplicarSmtp(atualizada);
        } else {
          setHasPassword(!!payload.password || hasPassword);
          setSmtpSalvo(valores);
          resetSmtp({ ...valores, password: "" });
        }
        setStatus("Configuração SMTP deste computador salva com sucesso.");
      }
      return true;
    } catch (error: any) {
      const msg = typeof error === "string" ? error : (error?.message || "Falha ao salvar configuração SMTP.");
      if (msg.includes("Conflito de concorrência")) {
        setStatus(await atualizarSmtpAposConflito(SmtpConfigService.buscar, aplicarSmtp, msg));
      } else {
        setStatus(msg);
      }
    } finally {
      setSaving(false);
    }
  }

  async function handleSmtpEditToggle(nextValue: boolean, destino: DestinoSmtp = smtpDestino) {
    if (!nextValue) {
      setSmtpEditUnlocked(false);
      // Fechar volta o formulário ao que está em uso (base do aviso de "não salvo").
      setSmtpSalvo(smtpEmUso);
      resetSmtp({ ...smtpEmUso, password: "" });
      return;
    }

    const liberado = await ensureSensitiveAccess({
      title: "Liberar edição de SMTP",
      description: "Informe o PIN para permitir alterações na configuração padrão de SMTP.",
      permission: SENSITIVE_PERMISSIONS.COMMUNICATION_SETTINGS,
    });

    if (!liberado) {
      setSmtpEditUnlocked(false);
      setStatus("Edição SMTP não liberada. PIN/Admin necessário.");
      return false;
    }

    const { valores } = baseDoDestino(smtpCompleta, destino);
    setSmtpDestino(destino);
    setSmtpSalvo(valores);
    resetSmtp({ ...valores, password: "" });
    setSmtpEditUnlocked(true);
    setStatus(destino === "empresa"
      ? "Edição liberada: as alterações valem para todos os computadores da empresa."
      : "Edição liberada: as alterações valem só para este computador.");
    return true;
  }

  async function onSubmitWhatsapp(values: WhatsappFormValues) {
    const liberado = await ensureSensitiveAccess({
      title: "Salvar configuração do WhatsApp",
      description: "Informe o PIN para salvar credenciais e parâmetros do WhatsApp.",
      permission: SENSITIVE_PERMISSIONS.COMMUNICATION_SETTINGS,
    });
    if (!liberado) {
      setWhatsappStatus("Salvamento do WhatsApp não autorizado. PIN/permissão necessários.");
      return;
    }

    setSavingWhatsapp(true);
    setWhatsappStatus(null);

    try {
      const payload: WhatsappConfigInput = {
        provider: "EVOLUTION",
        api_url: values.api_url.trim(),
        token: values.token.trim() || undefined,
      };

      await WhatsappConfigService.salvar(payload);
      setWhatsappHasToken(!!payload.token || whatsappHasToken);
      setWhatsappSalvo({ provider: payload.provider, api_url: payload.api_url });
      resetWhatsapp({ provider: payload.provider, api_url: payload.api_url, token: "" });
      setWhatsappStatus("Configuração do WhatsApp salva com sucesso.");
    } catch (error: any) {
      const msg = typeof error === "string" ? error : (error?.message || "Falha ao salvar configuração do WhatsApp.");
      setWhatsappStatus(msg);
    } finally {
      setSavingWhatsapp(false);
    }
  }

  async function onSubmitPhotoTunnel() {
    const liberado = await ensureSensitiveAccess({
      title: "Salvar túnel de fotos",
      description: "Informe o PIN para salvar o token do Cloudflare Tunnel.",
      permission: SENSITIVE_PERMISSIONS.COMMUNICATION_SETTINGS,
    });
    if (!liberado) {
      setPhotoTunnelStatus("Salvamento do túnel de fotos não autorizado. PIN/permissão necessários.");
      return;
    }

    setSavingPhotoTunnel(true);
    setPhotoTunnelStatus(null);

    try {
      await PhotoTunnelConfigService.salvar({
        token: photoTunnelToken.trim() || undefined,
      });
      const config = await PhotoTunnelConfigService.buscar();
      setPhotoTunnelHasToken(!!config?.has_token);
      setPhotoTunnelEnvOverride(!!config?.env_override);
      setPhotoTunnelPublicHost(config?.public_host || "fotos.bmitag.com.br");
      setPhotoTunnelToken("");
      setPhotoTunnelStatus(
        photoTunnelToken.trim()
          ? "Token do túnel nomeado salvo. O QR usará https://fotos.bmitag.com.br (um PC por vez)."
          : "Token removido. O QR volta ao túnel automático — cada PC com o próprio endereço.",
      );
    } catch (error: any) {
      const msg = typeof error === "string" ? error : (error?.message || "Falha ao salvar o token do túnel de fotos.");
      setPhotoTunnelStatus(msg);
    } finally {
      setSavingPhotoTunnel(false);
    }
  }

  async function atualizarEstadoSeguranca() {
    await refreshStatus();
    await loadAuditEvents();
    await loadProfilesCatalog();
    await loadSchemaStatus();
    await loadBackupToolsStatus();
    await loadSupportStatus();
  }

  async function gerarBackupBanco(adminPin?: string) {
    const liberado = await ensureSensitiveAccess({
      title: "Gerar backup do banco",
      description: "Informe o PIN de administrador para gerar um backup PostgreSQL.",
      permission: SENSITIVE_PERMISSIONS.MANAGE_PROFILES,
    });
    if (!liberado) {
      return;
    }

    setBackupBusy(true);
    setBackupError(null);
    setBackupMessage(null);

    try {
      const result = await db.gerarBackupPostgres(adminPin);
      setBackupMessage(`Backup gerado com sucesso em ${result.file_path}.`);
      await loadBackupToolsStatus();
    } catch (error: any) {
      setBackupError(error?.message || error?.toString() || "Falha ao gerar o backup PostgreSQL.");
    } finally {
      setBackupBusy(false);
      await loadAuditEvents();
    }
  }

  async function restaurarBackupBanco(adminPin: string) {
    if (!restoreFilePath.trim()) {
      setRestoreError("Informe o caminho completo do arquivo de backup.");
      return;
    }

    if (!restoreMode) {
      setRestoreError("Use um arquivo com extensão .dump ou .sql para o restore.");
      return;
    }

    if (restoreConfirmText.trim().toUpperCase() !== "RESTAURAR") {
      setRestoreError("Digite RESTAURAR para confirmar a substituição da base atual.");
      return;
    }

    const liberado = await ensureSensitiveAccess({
      title: "Restaurar backup do banco",
      description: "Informe o PIN de administrador para restaurar um backup PostgreSQL.",
      permission: SENSITIVE_PERMISSIONS.MANAGE_PROFILES,
    });
    if (!liberado) {
      return;
    }

    setRestoreBusy(true);
    setRestoreError(null);
    setRestoreMessage(null);

    try {
      const result = await db.restaurarBackupPostgres(restoreFilePath.trim(), restoreConfirmText, adminPin);
      const concessao = backupToolsStatus?.exige_pin
        ? " Confira a concessão de administrador da plataforma no banco restaurado."
        : "";
      setRestoreMessage(`Restore concluído via ${result.restored_with} em ${new Date(result.restored_at).toLocaleString("pt-BR")}.${concessao}`);
      setRestoreConfirmText("");
      await loadSchemaStatus();
      await loadBackupToolsStatus();
    } catch (error: any) {
      setRestoreError(error?.message || error?.toString() || "Falha ao restaurar o backup PostgreSQL.");
    } finally {
      setRestoreBusy(false);
      await loadAuditEvents();
    }
  }

  async function exportarAuditoriaCsv() {
    if (!filteredAuditEvents.length) {
      setSecurityMessage("Nenhum evento de auditoria corresponde aos filtros atuais.", "info");
      return;
    }

    const escapeCsv = (value: unknown) => {
      const text = value == null ? "" : String(value);
      return `"${text.replace(/"/g, '""')}"`;
    };

    const lines = [
      ["id", "evento", "perfil", "sucesso", "detalhes", "data"].map(escapeCsv).join(","),
      ...filteredAuditEvents.map((event) => [
        event.id,
        event.event_type,
        event.profile_name || "sistema",
        event.success ? "sucesso" : "falha",
        event.details || "",
        event.created_at || "",
      ].map(escapeCsv).join(",")),
    ];

    const bytes = Array.from(new TextEncoder().encode(`\uFEFF${lines.join("\n")}`));
    const timestamp = new Date().toISOString().replace(/[.:]/g, "-");

    try {
      await db.salvarArquivoTemp(bytes, `auditoria-seguranca-${timestamp}.csv`);
      await SensitiveAccessService.registerAuditExport({
        search: auditSearch.trim() || undefined,
        outcome: auditOutcomeFilter === "ALL" ? undefined : auditOutcomeFilter,
        profileId: auditProfileFilter === "ALL" ? undefined : Number(auditProfileFilter),
        exportedCount: filteredAuditEvents.length,
      });
      setSecurityMessage("CSV da auditoria exportado para a pasta temporária do app.", "info");
    } catch (error: any) {
      setSecurityMessage(error?.message || error?.toString() || "Falha ao exportar a auditoria.");
    }
  }

  async function exportarPacoteSuporte() {
    setSupportBusy(true);
    setSupportError(null);
    setSupportMessage(null);
    try {
      const result: LocalSupportBundleResult = await db.exportarPacoteSuporteLocal();
      setSupportMessage(`Pacote de suporte exportado com sucesso em ${result.file_path}.`);
      await loadSupportStatus();
      await loadAuditEvents();
    } catch (error: any) {
      setSupportError(error?.message || error?.toString() || "Falha ao exportar o pacote de suporte local.");
    } finally {
      setSupportBusy(false);
    }
  }

  async function handleSecurityAdminToggle(nextValue: boolean) {
    if (!nextValue) {
      setSecurityAdminUnlocked(false);
      setSecurityMessage("Exclusão de perfis bloqueada novamente.", "info");
      return;
    }

    const liberado = await ensureSensitiveAccess({
      title: "Liberar exclusão de perfis",
      description: "Informe o PIN do administrador para liberar a exclusão permanente de perfis.",
      permission: SENSITIVE_PERMISSIONS.MANAGE_PROFILES,
    });

    if (!liberado) {
      setSecurityAdminUnlocked(false);
      setSecurityMessage("Exclusão de perfis não liberada. Confirme o PIN de administrador.");
      return;
    }

    setSecurityAdminUnlocked(true);
    setSecurityMessage("Exclusão de perfis liberada para esta sessão.", "info");
  }

  async function handleInactivityToggle(enabled: boolean) {
    setSecurityBusy(true);
    try {
      const result = await db.salvarConfigInatividade(enabled);
      setInactivityLockEnabled(result.inactivity_lock_enabled);
      toast.success("Configuração salva");
    } catch (error: any) {
      setSecurityMessage(error?.message || error?.toString() || "Falha ao salvar configuração de inatividade.");
    } finally {
      setSecurityBusy(false);
    }
  }

  async function handleDeleteSuccess() {
    setSecurityMessage("Perfil excluído permanentemente.", "success");
    await atualizarEstadoSeguranca();
  }

  const integracoesCarregando = (canConfigureSmtp && loading) ||
    (canConfigureWhatsapp && whatsappLoading) || (canConfigurePhotoTunnel && photoTunnelLoading);

  return (
    <EscopoAvisoAoSair aviso={avisoAoSair}>
    <div className="space-y-secao">
      <PageHeader titulo="Configurações" />
      {avisoAoSair.dialogo}

      <Tabs
        value={tab}
        onValueChange={trocarDeAba}
        orientation="vertical"
        className="grid grid-cols-[minmax(0,1fr)] overflow-hidden rounded-2xl border bg-card lg:grid-cols-[260px_minmax(0,1fr)]"
      >
        <TabsList
          classeMarca="-inset-px rounded-xl border border-border bg-card shadow-sm lg:border-l-2 lg:border-l-primary"
          className="flex h-auto flex-row items-stretch justify-start gap-1 overflow-x-auto rounded-none border-b bg-muted/40 p-3 lg:flex-col lg:border-b-0 lg:border-r">
          {([
            ["geral", true],
            ["smtp", abas.integracoes],
            ["portal", abas.portal],
            ["infra", canManageProfiles],
            ["seguranca", canManageProfiles],
            ["observabilidade", canManageProfiles],
          ] as const)
            .filter(([, visivel]) => visivel)
            .map(([valor]) => (
              <TabsTrigger
                key={valor}
                value={valor}
                className="flex min-h-11 shrink-0 items-center justify-start whitespace-nowrap rounded-xl border border-transparent px-3 py-2 text-left font-semibold text-foreground shadow-none lg:w-full"
              >
                <span className="text-sm">{ROTULO_ABA[valor]}</span>
              </TabsTrigger>
            ))}
          {podeDesbloquear && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="shrink-0 lg:mt-2 lg:w-full"
              onClick={() => void ensureSensitiveAccess({
                title: "Configurações da empresa",
                description: "Informe o PIN para ver integrações, banco e segurança.",
                anyPermission: CONFIGURACOES_DA_EMPRESA,
              })}
            >
              <Lock className="mr-2 h-4 w-4" aria-hidden="true" />
              Desbloquear as da empresa
            </Button>
          )}
        </TabsList>

        <ConfiguracoesTabGeral conectado={!connectionUnavailable} />

        {tab === "smtp" && integracoesCarregando ? (
          <TabsContent value="smtp" className="p-5">
            <CarregandoSkeleton rotulo="Carregando integrações"><SkeletonFormulario campos={6} /></CarregandoSkeleton>
          </TabsContent>
        ) : tab === "smtp" && <ConfiguracoesTabIntegracoes
          key={integracoesDescartadas}
          canConfigureSmtp={canConfigureSmtp}
          canConfigureWhatsapp={canConfigureWhatsapp}
          register={register}
          handleSubmit={handleSubmit}
          control={control}
          onSubmit={onSubmit}
          saving={saving}
          status={status}
          smtpEditUnlocked={smtpEditUnlocked}
          handleSmtpEditToggle={handleSmtpEditToggle}
          hasPassword={hasPassword}
          smtpDetalhes={smtpCompleta?.detalhes_origem ?? null}
          smtpDestino={smtpDestino}
          senhaNoDestino={senhaNoDestino}
          smtpOcupado={smtpOcupado}
          onPromoverSmtp={onPromoverSmtp}
          registerWhatsapp={registerWhatsapp}
          handleSubmitWhatsapp={handleSubmitWhatsapp}
          onSubmitWhatsapp={onSubmitWhatsapp}
          savingWhatsapp={savingWhatsapp}
          whatsappStatus={whatsappStatus}
          whatsappHasToken={whatsappHasToken}
          canConfigurePhotoTunnel={canConfigurePhotoTunnel}
          photoTunnelToken={photoTunnelToken}
          onPhotoTunnelTokenChange={setPhotoTunnelToken}
          onSubmitPhotoTunnel={onSubmitPhotoTunnel}
          savingPhotoTunnel={savingPhotoTunnel}
          photoTunnelStatus={photoTunnelStatus}
          photoTunnelHasToken={photoTunnelHasToken}
          photoTunnelEnvOverride={photoTunnelEnvOverride}
          photoTunnelPublicHost={photoTunnelPublicHost}
          resumoSmtp={smtpEmUso}
          whatsappUrl={watchWhatsapp("api_url")}
        />}

        {abas.portal && <ConfiguracoesTabPortal />}

        {canManageProfiles && (
          <ConfiguracoesTabInfra
            key={`${tab}:${accessStatus?.active_profile_id ?? ""}`}
            canManageProfiles={canManageProfiles}
            schemaLoading={schemaLoading}
            schemaStatus={schemaStatus}
            schemaError={schemaError}
            loadSchemaStatus={loadSchemaStatus}
            backupLoading={backupLoading}
            backupToolsStatus={backupToolsStatus}
            backupError={backupError}
            backupMessage={backupMessage}
            backupBusy={backupBusy}
            restoreFilePath={restoreFilePath}
            setRestoreFilePath={setRestoreFilePath}
            restoreConfirmText={restoreConfirmText}
            setRestoreConfirmText={setRestoreConfirmText}
            restoreBusy={restoreBusy}
            restoreError={restoreError}
            restoreMessage={restoreMessage}
            restoreMode={restoreMode}
            restoreReady={restoreReady}
            loadBackupToolsStatus={loadBackupToolsStatus}
            gerarBackupBanco={gerarBackupBanco}
            restaurarBackupBanco={restaurarBackupBanco}
          />
        )}

        {canManageProfiles && (
          <ConfiguracoesTabObservabilidade
            supportLoading={supportLoading}
            supportStatus={supportStatus}
            supportError={supportError}
            supportMessage={supportMessage}
            supportBusy={supportBusy}
            loadSupportStatus={loadSupportStatus}
            exportarPacoteSuporte={exportarPacoteSuporte}
            auditSearch={auditSearch}
            setAuditSearch={setAuditSearch}
            auditOutcomeFilter={auditOutcomeFilter}
            setAuditOutcomeFilter={setAuditOutcomeFilter}
            auditProfileFilter={auditProfileFilter}
            setAuditProfileFilter={setAuditProfileFilter}
            auditProfileOptions={auditProfileOptions}
            filteredAuditEvents={filteredAuditEvents}
            exportarAuditoriaCsv={exportarAuditoriaCsv}
          />
        )}

        {canManageProfiles && (
          <ConfiguracoesTabSeguranca
            canManageProfiles={canManageProfiles}
            securityAdminUnlocked={securityAdminUnlocked}
            securityBusy={securityBusy}
            handleSecurityAdminToggle={handleSecurityAdminToggle}
            accessStatus={accessStatus}
            managedProfileId={managedProfileId}
            setManagedProfileId={setManagedProfileId}
            profilesCatalog={profilesCatalog}
            managedProfile={managedProfile}
            securityMessage={securityMessage}
            securityMessageVariant={securityFeedback?.variant}
            onClearSecurityMessage={() => setSecurityMessage(null)}
            inactivityLockEnabled={inactivityLockEnabled}
            onToggleInactivityLock={handleInactivityToggle}
            deleteDialogOpen={deleteDialogOpen}
            onDeleteDialogOpenChange={setDeleteDialogOpen}
            onDeleteSuccess={handleDeleteSuccess}
          />
        )}

      </Tabs>
    </div>
    </EscopoAvisoAoSair>
  );
}

/** Itens da navegação lateral de Configurações: nome e o que tem dentro. */
/** Mesmas permissões que abriam a rota antes da aba Geral. */
const CONFIGURACOES_DA_EMPRESA: SensitivePermission[] = [
  SENSITIVE_PERMISSIONS.MANAGE_PROFILES,
  SENSITIVE_PERMISSIONS.COMMUNICATION_SETTINGS,
  SENSITIVE_PERMISSIONS.MANAGE_STATUS_LINKS,
];

const ROTULO_ABA: Record<AbaConfiguracoesId, string> = {
  geral: "Geral",
  smtp: "Integrações",
  portal: "Portal do Cliente",
  infra: "Banco de dados",
  seguranca: "Segurança",
  observabilidade: "Suporte e logs",
};
