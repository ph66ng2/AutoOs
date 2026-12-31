import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { nextPollDelay } from "@/lib/poll-backoff";
import { lerUltimoPerfilLogin, salvarUltimoPerfilLogin, selecionarUltimoPerfilLogin } from "@/lib/ultimo-perfil-login";
import { ShieldAlert, ShieldCheck, ShieldOff } from "lucide-react";
import { useTemaDoPerfil } from "@/hooks/useTemaDoPerfil";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { useBootUi } from "@/components/BootUi";
import { erroPinNovo } from "@/lib/pin-rules";
import { ProfileSessionDialog, type FirstAccessOrigin } from "@/components/ProfileSessionDialog";
import { definirTecnicosDaEmpresa } from "@/lib/tecnicos";
import { definirCopiaGerencia } from "@/lib/copia-gerencia";
import { cacheDaEquipe, chaveDaSessaoEquipe, definirSessaoEquipe, invalidarEquipe } from "@/lib/equipe-cache";
import { assinarMudancas } from "@/lib/ao-vivo";
import { db } from "@/lib/db";
import { FirstAccessBridge } from "@/components/perfil/FirstAccessBridge";
import { PasswordRecoveryDialog } from "@/components/PasswordRecoveryDialog";
import { PrimeiroAcessoWizard } from "@/components/perfil/PrimeiroAcessoWizard";
import { toast } from "sonner";
import { SensitiveAccessService } from "@/lib/sensitive-access";
import { isTemporaryDatabaseAccessMessage, sensitiveAccessErrorMessage } from "@/lib/sensitive-access-error";
import { pareceFalhaDeConexao } from "@/lib/database-health";
import { registerSensitiveAccessPrompt } from "@/lib/sensitive-action-retry";
import { useRecarregarAoDesbloquear } from "@/hooks/useRecarregarAoDesbloquear";
import { requestTour } from "@/lib/tour-request";
import { movimentoReduzido } from "@/lib/preferencias-computador";
import { chaveDaSessaoFinancas, definirSessaoFinancas } from "@/lib/financas-cache";
import { CarregandoSkeleton, SkeletonPagina } from "@/components/ui/skeleton";
import {
  SENSITIVE_PERMISSION_LABELS,
  type SecurityProfile,
  type SensitiveAccessStatus,
  type SensitivePermission,
} from "@/types";

interface SensitiveAccessPromptOptions {
  title?: string;
  description?: string;
  permission?: SensitivePermission;
  /** Libera se o perfil tiver qualquer uma destas (além de `permission`, se informada). */
  anyPermission?: SensitivePermission[];
}

interface ProfileSelectorOptions {
  title?: string;
  description?: string;
}

type SensitiveDialogMode = "startup" | "selector" | "sensitive";

interface SensitiveAccessContextValue {
  status: SensitiveAccessStatus | null;
  loading: boolean;
  connectionUnavailable: boolean;
  /** 0–100 durante o primeiro arranque (conexão com backend / status sensível). */
  bootProgress: number;
  refreshStatus: () => Promise<void>;
  ensureSensitiveAccess: (options?: SensitiveAccessPromptOptions) => Promise<boolean>;
  openProfileSelector: (options?: ProfileSelectorOptions) => Promise<boolean>;
  lockSensitiveAccess: () => Promise<void>;
  hasPermission: (permission: SensitivePermission) => boolean;
  hasAnyPermission: (list: SensitivePermission[]) => boolean;
  setActiveProfile: (profileId: number, pin: string) => Promise<void>;
  /** Primeiro acesso (código, nome e visual) aberto: outras telas de entrada esperam. */
  firstAccessOpen: boolean;
}

const defaultPrompt: SensitiveAccessPromptOptions = {
  title: "Acesso sensível",
  description: "Informe o PIN para continuar com esta ação.",
};

/**
 * Sem exigência: libera. Com `permission` única e/ou `anyPermission`:
 * libera se o perfil tem a única OU qualquer uma da lista.
 */
export function profileHasPermission(
  status: SensitiveAccessStatus | null,
  permission?: SensitivePermission,
  anyPermission?: SensitivePermission[],
) {
  const hasAny = !!anyPermission && anyPermission.length > 0;
  if (!permission && !hasAny) {
    return true;
  }

  if (!status) {
    return false;
  }

  if (permission && status.permissions.includes(permission)) {
    return true;
  }

  return hasAny && anyPermission.some((item) => status.permissions.includes(item));
}

export function permissionDescription(permission?: SensitivePermission, anyPermission?: SensitivePermission[]) {
  const labels: string[] = [];
  if (permission) {
    labels.push(SENSITIVE_PERMISSION_LABELS[permission]);
  }
  for (const item of anyPermission ?? []) {
    const label = SENSITIVE_PERMISSION_LABELS[item];
    if (!labels.includes(label)) {
      labels.push(label);
    }
  }
  return labels.length > 0 ? labels.join(" ou ") : "executar esta ação";
}

/**
 * Libera a rota se não exige permissão, se o perfil tem a permissão única,
 * ou se tem pelo menos uma das permissões da lista.
 */
export function routeAllows(
  permissions: SensitivePermission[],
  required?: SensitivePermission | SensitivePermission[],
): boolean {
  if (!required) {
    return true;
  }

  if (Array.isArray(required)) {
    return required.some((permission) => permissions.includes(permission));
  }

  return permissions.includes(required);
}

const SensitiveAccessContext = createContext<SensitiveAccessContextValue | null>(null);

/** Tempo do cadeadinho abrindo no campo do PIN depois de um PIN certo. */
const PIN_ACCEPTED_MS = 800;
/** Nova tentativa do status logo depois de uma falha de conexão, em vez de esperar 30-60 s. */
const RECONEXAO_RAPIDA_MS = 3_000;
/** Conexão usada há menos de 30 s não leva ping: aquecer de novo antes disso não ganha nada. */
const INTERVALO_AQUECIMENTO_MS = 15_000;
const KEYRING_BLOCKED_MESSAGE = "O cofre de senhas do sistema está bloqueado ou indisponível. Desbloqueie-o e tente de novo.";

export function SensitiveAccessProvider({ children }: { children: ReactNode }) {
  const { bootAnimationComplete } = useBootUi();
  const [status, setStatus] = useState<SensitiveAccessStatus | null>(null);
  // Avisos ao vivo de quando a sessão estava bloqueada se perderam: desbloqueou, todas recarregam.
  useRecarregarAoDesbloquear(status);
  // Técnicos e e-mails profissionais (lib/tecnicos), que e-mail e PDF consultam por nome, e a
  // cópia da gerência (lib/copia-gerencia): só da empresa da sessão, pelo backend, nunca da lista
  // geral de perfis (outras empresas, desativados). Ao trocar de perfil (e de empresa), bloquear
  // ou desbloquear, o registro anterior é apagado antes de qualquer envio; desbloqueada, recarrega
  // também quando a equipe muda aqui, ao voltar o foco da janela ou ao reconectar (ao-vivo), para
  // a marcação "faz atendimento técnico" feita em outro computador chegar sem sair da tela.
  const versaoDaEquipe = (status?.profiles ?? [])
    .map((p) => [p.id, p.nome, p.ativo, p.atende_tecnico, p.email_profissional].join("|"))
    .join(";");
  const [pedidoDaEquipe, setPedidoDaEquipe] = useState(0);
  const sessaoEquipe = chaveDaSessaoEquipe(status);
  useLayoutEffect(() => definirSessaoEquipe(sessaoEquipe), [sessaoEquipe]);
  useLayoutEffect(() => () => definirSessaoEquipe(null), []);
  useEffect(() => {
    definirTecnicosDaEmpresa([]);
    definirCopiaGerencia(null);
  }, [status?.active_profile_id, status?.unlocked]);
  // Cache de Finanças (só em memória): troca de perfil ou empresa, bloqueio e perda da permissão
  // de gastos apagam o que estava guardado, para um perfil nunca ver os números lidos por outro.
  const sessaoFinancas = chaveDaSessaoFinancas(status);
  useEffect(() => definirSessaoFinancas(sessaoFinancas), [sessaoFinancas]);
  useEffect(() => {
    if (!status?.active_profile_id || !status.unlocked) return;
    let vivo = true;
    Promise.resolve()
      .then(() => db.listarTecnicosDaEmpresa())
      .then((lista) => { if (vivo) definirTecnicosDaEmpresa(lista); })
      .catch(() => { if (vivo) definirTecnicosDaEmpresa([]); });
    Promise.resolve()
      .then(() => db.copiaGerenciaDaEmpresa())
      .then((valor) => { if (vivo) definirCopiaGerencia(valor); })
      .catch(() => { if (vivo) definirCopiaGerencia(null); });
    return () => { vivo = false; };
  }, [status?.active_profile_id, status?.unlocked, versaoDaEquipe, pedidoDaEquipe]);
  const [loading, setLoading] = useState(true);
  const [connectionUnavailable, setConnectionUnavailable] = useState(false);
  const refreshFailuresRef = useRef(0);
  /** Primeira falha de conexão do status: a tela mostra "Reconectando" e tenta de novo logo, sem erro. */
  const [reconectando, setReconectando] = useState(false);
  const tentativaRapidaRef = useRef(false);
  const reconexaoTimerRef = useRef<number | undefined>(undefined);
  const refreshStatusRef = useRef<() => Promise<void>>(async () => undefined);
  const jaTeveStatusRef = useRef(false);
  const [bootProgress, setBootProgress] = useState(6);
  const [dialogOpen, setDialogOpen] = useState(false);
  const [dialogMode, setDialogMode] = useState<SensitiveDialogMode>("sensitive");
  const [promptOptions, setPromptOptions] = useState<SensitiveAccessPromptOptions>(defaultPrompt);
  const [recoveryOpen, setRecoveryOpen] = useState(false);
  const [pin, setPin] = useState("");
  const [confirmPin, setConfirmPin] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [selectedProfileId, setSelectedProfileId] = useState<string>("");
  const [firstAccess, setFirstAccess] = useState<{ profileId: number; needsCode: boolean; recovery: boolean } | null>(null);
  /** Transição da tela de perfis para o primeiro acesso: a janela de perfis fica aberta até o cadeado pousar. */
  const [firstAccessOrigin, setFirstAccessOrigin] = useState<FirstAccessOrigin | null>(null);
  /**
   * Pedidos esperando a janela (ação sensível, troca de perfil). Com a sessão bloqueada, a tela de
   * login atende todos de uma vez: quem chega com ela já aberta entra na fila e não a substitui.
   */
  const resolversRef = useRef<((value: boolean) => void)[]>([]);
  const startupPromptedRef = useRef(false);
  const unlockedSinceBootRef = useRef(false);
  const bootPhasesTrackedRef = useRef(true);
  const dialogOpenRef = useRef(false);
  const statusErrorRef = useRef<string | null>(null);

  useEffect(() => {
    dialogOpenRef.current = dialogOpen;
  }, [dialogOpen]);

  // Aquece as conexões do login ao abrir a tela de PIN e ao começar a digitar: o ping (conexão
  // parada há mais de 30 s) ou a reconexão (PC suspenso, Wi-Fi trocado) acontece enquanto a pessoa
  // digita, e não depois do "Entrar". No máximo uma vez a cada 15 s.
  const ultimoAquecimentoRef = useRef(0);
  const aquecerConexao = useCallback(() => {
    const agora = Date.now();
    if (agora - ultimoAquecimentoRef.current < INTERVALO_AQUECIMENTO_MS) return;
    ultimoAquecimentoRef.current = agora;
    void SensitiveAccessService.aquecerConexao();
  }, []);
  useEffect(() => {
    if (dialogOpen) aquecerConexao();
  }, [dialogOpen, aquecerConexao]);

  useEffect(() => {
    if (status?.unlocked) {
      unlockedSinceBootRef.current = true;
    }
  }, [status]);

  const refreshStatus = useCallback(async () => {
    if (bootPhasesTrackedRef.current) {
      setBootProgress((p) => Math.max(p, 14));
    }
    try {
      if (bootPhasesTrackedRef.current) {
        setBootProgress((p) => Math.max(p, 38));
      }
      const nextStatus = await SensitiveAccessService.status();
      if (bootPhasesTrackedRef.current) {
        setBootProgress((p) => Math.max(p, 86));
      }
      setStatus(nextStatus);
      jaTeveStatusRef.current = true;
      setConnectionUnavailable(false);
      refreshFailuresRef.current = 0;
      tentativaRapidaRef.current = false;
      setReconectando(false);
      window.clearTimeout(reconexaoTimerRef.current);
      // Banco de volta: some o erro da consulta periódica e qualquer aviso passageiro de conexão.
      const statusError = statusErrorRef.current;
      setError((current) => current && (current === statusError || isTemporaryDatabaseAccessMessage(current)) ? null : current);
      statusErrorRef.current = null;

      // Pré-selecionar o último perfil usado, se ainda existir e estiver ativo
      const preferredProfileId = selecionarUltimoPerfilLogin(
        nextStatus.profiles,
        lerUltimoPerfilLogin(),
        nextStatus.active_profile_id ?? null,
      );
      setSelectedProfileId((current) => {
        const selectedStillAvailable = nextStatus.profiles.some(
          (profile) => String(profile.id) === current && profile.ativo !== false
        );
        return dialogOpenRef.current && selectedStillAvailable ? current : preferredProfileId;
      });

      if (!startupPromptedRef.current && nextStatus.profiles.length > 0) {
        startupPromptedRef.current = true;
        setDialogMode("startup");
        setPromptOptions({
          title: "Quem está usando?",
          description: "Escolha seu perfil e informe o PIN para entrar.",
        });
        setPin("");
        setError(null);
        setBusy(false);
        setDialogOpen(true);
      }
    } catch (refreshError: any) {
      // Com a tela já montada, a primeira falha de conexão não vira erro: o backend já tentou uma
      // conexão nova; aqui mostramos "Reconectando" e tentamos mais uma vez em instantes.
      if (jaTeveStatusRef.current && !tentativaRapidaRef.current && pareceFalhaDeConexao(refreshError)) {
        tentativaRapidaRef.current = true;
        setReconectando(true);
        window.clearTimeout(reconexaoTimerRef.current);
        reconexaoTimerRef.current = window.setTimeout(() => void refreshStatusRef.current(), RECONEXAO_RAPIDA_MS);
        return;
      }
      setReconectando(false);
      setConnectionUnavailable(true);
      refreshFailuresRef.current += 1;
      const message = sensitiveAccessErrorMessage(refreshError, "Não foi possível verificar o acesso sensível.");
      statusErrorRef.current = message;
      setError(message);
    } finally {
      if (bootPhasesTrackedRef.current) {
        setBootProgress(100);
        bootPhasesTrackedRef.current = false;
      }
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    let pedido = 0;
    const cancelar = assinarMudancas(["security_profiles"], (mudancas) => {
      setPedidoDaEquipe((n) => n + 1);
      const cache = cacheDaEquipe(sessaoEquipe);
      if (!cache) return;
      // Lista vazia = volta do foco ou reconexão: não é mudança na tabela, então não invalida a lista.
      // Os IPCs da lista completa e da auditoria renovam a sessão. Ao vivo, só o status.
      if (mudancas.length > 0) void invalidarEquipe(cache, true);
      const atual = ++pedido;
      void SensitiveAccessService.status().then((novoStatus) => {
        if (atual !== pedido || cacheDaEquipe(sessaoEquipe) !== cache) return;
        setStatus((statusAnterior) =>
          chaveDaSessaoEquipe(statusAnterior) === sessaoEquipe ? novoStatus : statusAnterior
        );
      }).catch(() => undefined);
    });
    return () => {
      pedido++;
      cancelar();
    };
  }, [sessaoEquipe]);

  useEffect(() => {
    refreshStatusRef.current = refreshStatus;
    void refreshStatus();
    return () => window.clearTimeout(reconexaoTimerRef.current);
  }, [refreshStatus]);

  useEffect(() => {
    // Backoff exponencial com teto: banco fora do ar não gera conexões a cada 30s.
    let timeoutId: number | undefined;
    let cancelled = false;
    const schedule = () => {
      timeoutId = window.setTimeout(async () => {
        await refreshStatus();
        if (!cancelled) schedule();
      }, nextPollDelay(refreshFailuresRef.current, 60_000, 30_000));
    };
    schedule();

    return () => {
      cancelled = true;
      window.clearTimeout(timeoutId);
    };
  }, [connectionUnavailable, refreshStatus]);

  // Abre o dialog de startup somente quando perfis ficam disponíveis E já existe sessão ativa
  // Evita conflito com AuthDialog (multi-tenant) que deve aparecer primeiro
  useEffect(() => {
    if (status && status.profiles.length > 0 && !startupPromptedRef.current && !loading && status.active_profile_id) {
      startupPromptedRef.current = true;
      setDialogMode("startup");
      setPromptOptions({
        title: "Quem está usando?",
        description: "Escolha seu perfil e informe o PIN para entrar.",
      });
      setPin("");
      setError(null);
      setBusy(false);
      setDialogOpen(true);
    }
  }, [status, loading]);

  // Login obrigatório = há perfis e a sessão está bloqueada (abertura do app, Ctrl+L, cadeado do
  // menu, inatividade, sessão expirada). Nesse estado a janela de perfis é a tela de login inteira,
  // abre sozinha e só sai entrando. Com a sessão aberta (trocar de perfil, PIN de uma ação sensível
  // sem a permissão), é uma janela comum que fecha com Esc, clique fora ou Fechar.
  const sessaoBloqueada = Boolean(status && status.profiles.length > 0 && !status.unlocked);
  const sessaoBloqueadaRef = useRef(sessaoBloqueada);
  sessaoBloqueadaRef.current = sessaoBloqueada;

  useEffect(() => {
    if (!sessaoBloqueada || dialogOpen || firstAccess) return;
    const ativo = status?.active_profile_id ?? null;
    setDialogMode("startup");
    setPromptOptions({
      title: "Quem está usando?",
      description: "Escolha seu perfil e informe o PIN para entrar.",
    });
    setSelectedProfileId(selecionarUltimoPerfilLogin(status?.profiles ?? [], lerUltimoPerfilLogin(), ativo));
    setPin("");
    setConfirmPin("");
    setError(null);
    setBusy(false);
    setDialogOpen(true);
  }, [sessaoBloqueada, dialogOpen, firstAccess, status]);

  // O tema é do perfil: aplica o escolhido assim que a sessão dele abre. Perfil que nunca
  // escolheu (tema nulo) usa o padrão claro, em vez de herdar o tema de quem usou antes.
  const activeProfileForTheme = status?.unlocked
    ? status.profiles.find((profile) => profile.id === status.active_profile_id)
    : undefined;
  const profileTheme: "light" | "dark" | "system" | null = activeProfileForTheme
    ? (activeProfileForTheme.tema === "dark" || activeProfileForTheme.tema === "system" ? activeProfileForTheme.tema : "light")
    : null;
  useTemaDoPerfil(profileTheme, activeProfileForTheme?.id);

  // Perfil já autenticado que ainda não escolheu nome e visual (ex.: administrador
  // de uma instalação nova) passa pelo primeiro acesso sem a etapa do código.
  useEffect(() => {
    if (!status?.unlocked || firstAccess || dialogOpen) return;
    const active = status.profiles.find((profile) => profile.id === status.active_profile_id);
    if (active?.onboarding_pendente) setFirstAccess({ profileId: active.id, needsCode: false, recovery: false });
  }, [dialogOpen, firstAccess, status]);

  const resolvePending = useCallback((value: boolean) => {
    const pendentes = resolversRef.current;
    resolversRef.current = [];
    pendentes.forEach((resolver) => resolver(value));
  }, []);

  const resetDialogState = useCallback(() => {
    setPin("");
    setConfirmPin("");
    setError(null);
    setBusy(false);
    setSelectedProfileId(status?.active_profile_id ? String(status.active_profile_id) : "");
  }, [status?.active_profile_id]);

  // PIN aceito: o campo mostra o cadeadinho abrindo e só então a janela sai.
  // O temporizador pertence a esta janela: fechar a janela de qualquer jeito o cancela.
  const [pinAccepted, setPinAccepted] = useState(false);
  const acceptTimerRef = useRef<number | null>(null);
  const cancelAcceptTimer = useCallback(() => {
    if (acceptTimerRef.current !== null) {
      window.clearTimeout(acceptTimerRef.current);
      acceptTimerRef.current = null;
    }
    setPinAccepted(false);
  }, []);
  useEffect(() => () => {
    if (acceptTimerRef.current !== null) window.clearTimeout(acceptTimerRef.current);
  }, []);

  // A tela de login continua tela inteira enquanto o cadeadinho do PIN aceito abre (a sessão já
  // está aberta nesse instante); sem isso ela viraria janela por 800 ms antes de sair.
  const [abertaComoLogin, setAbertaComoLogin] = useState(false);
  useEffect(() => {
    if (!dialogOpen) setAbertaComoLogin(false);
    else if (sessaoBloqueada) setAbertaComoLogin(true);
    else if (!pinAccepted) setAbertaComoLogin(false);
  }, [dialogOpen, sessaoBloqueada, pinAccepted]);
  const telaInteira = sessaoBloqueada || (abertaComoLogin && pinAccepted);

  // O app por trás da tela de login fica inerte (sem foco por Tab, clique ou leitor de tela), além
  // do que o diálogo modal já faz. Também cobre os instantes sem a tela (abertura do primeiro acesso).
  const conteudoRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = conteudoRef.current;
    if (!el) return;
    if (telaInteira) el.setAttribute("inert", "");
    else el.removeAttribute("inert");
  }, [telaInteira]);

  const closeDialog = useCallback((result: boolean) => {
    // Sessão bloqueada: a tela de login só sai entrando. Nenhum Esc, clique fora ou onClose a dispensa.
    if (!result && sessaoBloqueadaRef.current) {
      return;
    }
    cancelAcceptTimer();
    setDialogOpen(false);
    resetDialogState();
    resolvePending(result);
  }, [resetDialogState, resolvePending, cancelAcceptTimer]);

  const closeDialogRef = useRef(closeDialog);
  closeDialogRef.current = closeDialog;
  const acceptPinAndClose = useCallback(() => {
    const reduced = movimentoReduzido();
    if (reduced) {
      closeDialogRef.current(true);
      return;
    }
    if (acceptTimerRef.current !== null) window.clearTimeout(acceptTimerRef.current);
    setPinAccepted(true);
    acceptTimerRef.current = window.setTimeout(() => {
      acceptTimerRef.current = null;
      closeDialogRef.current(true);
    }, PIN_ACCEPTED_MS);
  }, []);

  const ensureSensitiveAccess = useCallback(async (options?: SensitiveAccessPromptOptions) => {
    // Uma reabertura conclui só o pedido já aceito e cancela seu fechamento atrasado.
    if (acceptTimerRef.current !== null) closeDialogRef.current(true);
    const currentStatus = await SensitiveAccessService.status()
      .then((nextStatus) => {
        setConnectionUnavailable(false);
        return nextStatus;
      })
      .catch(() => status);
    if (currentStatus) {
      setStatus(currentStatus);
      const activeProfileId = currentStatus.active_profile_id ?? null;
      setSelectedProfileId((current) => {
        const selectedStillAvailable = currentStatus.profiles.some(
          (profile) => String(profile.id) === current && profile.ativo !== false
        );
        if (dialogOpenRef.current && selectedStillAvailable) return current;
        return currentStatus.unlocked
          ? (activeProfileId ? String(activeProfileId) : "")
          : selecionarUltimoPerfilLogin(currentStatus.profiles, lerUltimoPerfilLogin(), activeProfileId);
      });
      if (currentStatus.unlocked && profileHasPermission(currentStatus, options?.permission, options?.anyPermission)) {
        return true;
      }
    }

    // Sessão bloqueada com a tela de login já aberta: espera o mesmo login, sem trocar a tela.
    if (currentStatus && !currentStatus.unlocked && dialogOpenRef.current && sessaoBloqueadaRef.current) {
      return new Promise<boolean>((resolve) => { resolversRef.current.push(resolve); });
    }

    return new Promise<boolean>((resolve) => {
      resolversRef.current.push(resolve);
      setDialogMode("sensitive");
      const entradaInicial = Boolean(currentStatus && !currentStatus.unlocked && !unlockedSinceBootRef.current);
      setPromptOptions({
        ...defaultPrompt,
        ...options,
        ...(entradaInicial ? {
          title: "Quem está usando?",
          description: "Escolha seu perfil e informe o PIN para entrar.",
        } : {}),
      });
      setError(null);
      setPin("");
      if (currentStatus?.unlocked && !profileHasPermission(currentStatus, options?.permission, options?.anyPermission)) {
        setError(`O perfil ativo não possui permissão para ${permissionDescription(options?.permission, options?.anyPermission)}. Troque o perfil para continuar.`);
      }
      setDialogOpen(true);
    });
  }, [status]);

  // O primeiro acesso cobre a tela inteira (z-[90]) e a janela de PIN ficaria escondida atrás dele,
  // com a ação esperando para sempre. Enquanto ele está aberto, o pedido recusa na hora e a ação
  // devolve o erro de sessão bloqueada; o assistente pede o PIN dentro do próprio fluxo.
  const firstAccessOpenRef = useRef(false);
  firstAccessOpenRef.current = firstAccess !== null;
  useEffect(() => registerSensitiveAccessPrompt(() => firstAccessOpenRef.current
    ? Promise.resolve(false)
    : ensureSensitiveAccess({
      title: "PIN necessário para continuar",
      description: "Sua sessão está bloqueada. Informe o PIN e o AutoOS continuará esta ação automaticamente.",
    })), [ensureSensitiveAccess]);

  const openProfileSelector = useCallback(async (options?: ProfileSelectorOptions) => {
    // Uma reabertura conclui só o pedido já aceito e cancela seu fechamento atrasado.
    if (acceptTimerRef.current !== null) closeDialogRef.current(true);
    const currentStatus = await SensitiveAccessService.status()
      .then((nextStatus) => {
        setConnectionUnavailable(false);
        return nextStatus;
      })
      .catch(() => status);
    if (!currentStatus || currentStatus.profiles.length === 0) {
      toast.error("Nenhum perfil encontrado. Crie um perfil na aba Perfil.");
      return false;
    }

    setStatus(currentStatus);
    // Sessão bloqueada com a tela de login já aberta (ex.: o Balcão pedindo o PIN): espera o mesmo
    // login, sem trocar a tela nem o perfil já escolhido nela.
    if (!currentStatus.unlocked && dialogOpenRef.current && sessaoBloqueadaRef.current) {
      return new Promise<boolean>((resolve) => { resolversRef.current.push(resolve); });
    }
    const activeProfileId = currentStatus.active_profile_id ?? currentStatus.profiles[0].id;
    setSelectedProfileId(currentStatus.unlocked
      ? String(activeProfileId)
      : selecionarUltimoPerfilLogin(currentStatus.profiles, lerUltimoPerfilLogin(), activeProfileId));

    return new Promise<boolean>((resolve) => {
      resolversRef.current.push(resolve);
      setDialogMode("selector");
      setPromptOptions({
        title: options?.title || "Perfis da sessão",
        description: options?.description || "Veja as contas locais disponíveis e decida se quer continuar no perfil atual ou trocar de perfil.",
      });
      setPin("");
      setError(null);
      setBusy(false);
      setDialogOpen(true);
    });
  }, [status]);

  const lockSensitiveAccess = useCallback(async () => {
    // Limpa a sessão dos caches antes de aguardar o IPC de bloqueio.
    definirSessaoFinancas(null);
    definirSessaoEquipe(null);
    setStatus((atual) => atual && { ...atual, unlocked: false, can_manage_profiles: false });
    try {
      await SensitiveAccessService.lock();
      toast.success("Sessão bloqueada manualmente");
    } finally {
      await refreshStatus();
    }
  }, [refreshStatus]);

  const setActiveProfile = useCallback(async (profileId: number, pin: string) => {
    const nextStatus = await SensitiveAccessService.setActiveProfile(profileId, pin);
    setStatus(nextStatus);
    setConnectionUnavailable(false);
    setSelectedProfileId(nextStatus.active_profile_id ? String(nextStatus.active_profile_id) : "");
  }, []);

  const hasPermission = useCallback((permission: SensitivePermission) => {
    return profileHasPermission(status, permission);
  }, [status]);

  const hasAnyPermission = useCallback((list: SensitivePermission[]) => {
    return profileHasPermission(status, undefined, list);
  }, [status]);

  const submitSensitiveAccess = useCallback(async () => {
    setBusy(true);
    setError(null);

    try {
      const targetProfileId = selectedProfileId ? Number(selectedProfileId) : status?.active_profile_id ?? null;
      if (!targetProfileId) {
        setError("Selecione um perfil para continuar.");
        return;
      }

      const isCurrentSelection = targetProfileId === status?.active_profile_id;
      const shouldAskForPin =
        dialogMode !== "selector" || !isCurrentSelection || !status?.unlocked;

      if (!shouldAskForPin) {
        closeDialog(true);
        return;
      }

      // O status exibido pode ter sido obtido antes de uma limpeza/redefinição
      // do keyring. Relê o perfil ativo e o cofre antes de escolher entre criar PIN,
      // desbloquear ou entrar sem PIN (leitura leve: só o perfil ativo).
      const preparo = await SensitiveAccessService.prepararDesbloqueio();
      setConnectionUnavailable(false);
      const exibido = status?.profiles.find((profile) => profile.id === preparo.active_profile_id);
      if (
        preparo.active_profile_id !== status?.active_profile_id ||
        Boolean(preparo.pin_no_banco) !== Boolean(status?.pin_no_banco) ||
        (!preparo.pin_no_banco && preparo.keyring_bloqueado !== Boolean(status?.keyring_bloqueado)) ||
        (preparo.keyring_bloqueado && !status?.keyring_bloqueado) ||
        exibido?.pin_configured !== preparo.pin_configured ||
        exibido?.pin_required !== preparo.pin_required
      ) {
        // A tela estava desatualizada (cofre limpo, PIN criado em outra tentativa, cofre
        // travado): atualiza para o fluxo certo antes de seguir.
        setStatus(await SensitiveAccessService.status());
      }
      // Com o cofre de senhas indisponível `pin_configured` é desconhecido: nunca cair no caminho
      // "sem PIN" nem no de criar PIN. Para no aviso e deixa o usuário tentar de novo.
      if (preparo.keyring_bloqueado && (!preparo.pin_no_banco || targetProfileId === preparo.active_profile_id)) {
        setError(KEYRING_BLOCKED_MESSAGE);
        return;
      }

      let activeProfileId = preparo.active_profile_id;
      let activeProfile: Pick<SecurityProfile, "id" | "nome" | "role" | "pin_configured" | "pin_required"> | null = {
        id: preparo.active_profile_id,
        nome: preparo.nome,
        role: preparo.role,
        pin_configured: preparo.pin_configured,
        pin_required: preparo.pin_required,
      };

      if (targetProfileId && targetProfileId !== preparo.active_profile_id) {
        const workingStatus = await SensitiveAccessService.setActiveProfile(targetProfileId, pin, confirmPin);
        setStatus(workingStatus);
        const switchedProfile = workingStatus.profiles.find((profile) => profile.id === targetProfileId);
        if (workingStatus.unlocked && switchedProfile?.pin_configured) {
          if (!profileHasPermission(workingStatus, promptOptions.permission, promptOptions.anyPermission)) {
            setError(`O perfil ativo não possui permissão para ${permissionDescription(promptOptions.permission, promptOptions.anyPermission)}.`);
            return;
          }
          salvarUltimoPerfilLogin(targetProfileId);
          acceptPinAndClose();
          return;
        }
        activeProfileId = workingStatus.active_profile_id ?? targetProfileId;
        activeProfile = workingStatus.profiles.find((profile) => profile.id === activeProfileId) ?? null;
      }

      const displayedProfile = status?.profiles.find((profile) => profile.id === targetProfileId) ?? null;

      // A tela pode ter sido aberta antes de outra tentativa configurar o PIN.
      // Nunca use o PIN recém-digitado como se fosse o PIN antigo nesse caso.
      // Atualizamos a UI para o fluxo de desbloqueio e deixamos claro o motivo.
      if (
        displayedProfile?.role === "ADMIN" &&
        !displayedProfile.pin_configured &&
        activeProfile?.pin_configured
      ) {
        setPin("");
        setConfirmPin("");
        setError(
          `O PIN do perfil "${activeProfile.nome}" já foi configurado desde que esta tela foi aberta. ` +
          "A tela foi atualizada para desbloqueio: informe o PIN já criado ou use \"Esqueci minha senha\" para redefini-lo."
        );
        return;
      }

      if (activeProfile?.pin_required && !activeProfile.pin_configured) {
        setError(preparo.pin_no_banco
          ? "Este perfil ainda não tem PIN cadastrado. Peça um código de acesso ao administrador para criar o PIN."
          : "Este perfil ainda não tem PIN neste computador. Use o código que o administrador te passou para ativá-lo aqui.");
        return;
      }

      // Admin sem PIN: forçar configuração de PIN no primeiro acesso
      if (activeProfile?.role === "ADMIN" && !activeProfile?.pin_configured) {
        const pinInvalido = erroPinNovo(pin, confirmPin);
        if (pinInvalido) {
          setError(pinInvalido);
          return;
        }
        const nextStatus = await SensitiveAccessService.setActiveProfile(activeProfile.id, pin, confirmPin);
        setStatus(nextStatus);

        if (!profileHasPermission(nextStatus, promptOptions.permission, promptOptions.anyPermission)) {
          setError(`O perfil ativo não possui permissão para ${permissionDescription(promptOptions.permission, promptOptions.anyPermission)}.`);
          return;
        }

        salvarUltimoPerfilLogin(activeProfileId);

        closeDialog(true);
        return;
      }

      let nextStatus: SensitiveAccessStatus;
      if (activeProfile?.pin_configured) {
        nextStatus = await SensitiveAccessService.unlock(pin);
      } else {
        nextStatus = await SensitiveAccessService.unlockWithoutPin();
      }

      if (!profileHasPermission(nextStatus, promptOptions.permission, promptOptions.anyPermission)) {
        setStatus(nextStatus);
        setError(`O perfil ativo não possui permissão para ${permissionDescription(promptOptions.permission, promptOptions.anyPermission)}.`);
        return;
      }

      setStatus(nextStatus);

      // Lembrar último perfil usado para pré-selecionar na próxima inicialização
      salvarUltimoPerfilLogin(activeProfileId);

      acceptPinAndClose();
    } catch (submitError: any) {
      const message = sensitiveAccessErrorMessage(submitError, "Falha ao validar o acesso sensível.", status?.pin_no_banco);
      setError(message);
      if (isTemporaryDatabaseAccessMessage(message)) {
        setConnectionUnavailable(true);
        // Confere o banco logo em vez de esperar a consulta periódica: quando ele volta, o aviso
        // passageiro sai da tela sozinho (ver o sucesso de `refreshStatus`).
        window.clearTimeout(reconexaoTimerRef.current);
        reconexaoTimerRef.current = window.setTimeout(() => void refreshStatusRef.current(), RECONEXAO_RAPIDA_MS);
      }
    } finally {
      setBusy(false);
    }
  }, [closeDialog, acceptPinAndClose, pin, confirmPin, promptOptions.permission, promptOptions.anyPermission, selectedProfileId, status, dialogMode]);

  // A janela de perfis prendia o foco durante a transição: devolve-o ao campo do código.
  const focusFirstAccessCode = useCallback(() => {
    window.setTimeout(() => document.getElementById("primeiro-acesso-codigo")?.focus(), 0);
  }, []);

  /** Ainda há primeiro acesso em andamento? A ponte desmontada por um cancelamento não fecha a janela de perfis. */
  const firstAccessActiveRef = useRef(false);

  const startFirstAccess = useCallback((profileId: number, recovery = false, origin?: FirstAccessOrigin) => {
    // O pedido de perfil continua pendente: resolve quando a ativação terminar.
    setError(null);
    firstAccessActiveRef.current = true;
    setFirstAccess({ profileId, needsCode: true, recovery });
    if (origin && !recovery) {
      setFirstAccessOrigin(origin);
      return;
    }
    setDialogOpen(false);
    focusFirstAccessCode();
  }, [focusFirstAccessCode]);

  const finishFirstAccessBridge = useCallback(() => {
    setFirstAccessOrigin(null);
    if (!firstAccessActiveRef.current) return;
    setDialogOpen(false);
    focusFirstAccessCode();
  }, [focusFirstAccessCode]);

  const cancelFirstAccess = useCallback(() => {
    firstAccessActiveRef.current = false;
    setFirstAccessOrigin(null);
    setFirstAccess(null);
    setDialogOpen(true);
  }, []);

  const finishFirstAccess = useCallback(async (result: "tour" | "pular" | "ativado") => {
    const profileId = firstAccess?.profileId;
    if (result === "tour") {
      requestTour("completo");
    } else if (result === "pular") {
      try {
        setStatus(await SensitiveAccessService.markTourSeen());
      } catch {
        // Sem registro, o tour volta a ser oferecido no próximo acesso.
      }
    }
    if (profileId) {
      salvarUltimoPerfilLogin(profileId);
    }
    firstAccessActiveRef.current = false;
    setFirstAccess(null);
    resetDialogState();
    resolvePending(true);
  }, [firstAccess?.profileId, resetDialogState, resolvePending]);

  const value = useMemo<SensitiveAccessContextValue>(() => ({
    status,
    loading,
    connectionUnavailable,
    bootProgress,
    refreshStatus,
    ensureSensitiveAccess,
    openProfileSelector,
    lockSensitiveAccess,
    hasPermission,
    hasAnyPermission,
    setActiveProfile,
    firstAccessOpen: firstAccess !== null,
  }), [bootProgress, connectionUnavailable, ensureSensitiveAccess, firstAccess, hasAnyPermission, hasPermission, loading, lockSensitiveAccess, openProfileSelector, refreshStatus, setActiveProfile, status]);
  const firstAccessProfile = firstAccess
    ? status?.profiles.find((profile) => profile.id === firstAccess.profileId) ?? null
    : null;

  const activeProfile = status?.profiles.find((profile) => profile.id === status.active_profile_id) ?? null;
  const selectedProfile = status?.profiles.find((profile) => String(profile.id) === selectedProfileId) ?? activeProfile ?? null;

  return (
    <SensitiveAccessContext.Provider value={value}>
      {/* Com a sessão bloqueada o app por trás fica inerte: nem clique, nem Tab, nem leitor de tela. */}
      <div ref={conteudoRef} className="contents">
        {children}
      </div>

      <ProfileSessionDialog
        open={dialogOpen && bootAnimationComplete}
        telaInteira={telaInteira}
        mode={dialogMode}
        title={promptOptions.title || defaultPrompt.title || "Perfis"}
        description={promptOptions.description || defaultPrompt.description || ""}
        profiles={status?.profiles || []}
        activeProfileId={status?.active_profile_id}
        unlocked={Boolean(status?.unlocked)}
        selectedProfileId={selectedProfileId}
        selectedProfile={selectedProfile}
        pin={pin}
        confirmPin={confirmPin}
        busy={busy}
        error={error}
        reconnecting={reconectando}
        // Esc durante o voo do avatar cancela o primeiro acesso e deixa a janela de perfis aberta.
        onClose={() => (firstAccessOrigin ? cancelFirstAccess() : closeDialog(pinAccepted))}
        // Já o clique fora durante o voo (ex.: no assistente que está abrindo) não cancela nada.
        ignoreOutsideInteraction={firstAccessOrigin !== null}
        onSelectProfile={(profileId) => {
          setSelectedProfileId(profileId);
          setPin("");
          setConfirmPin("");
          setError(null);
        }}
        onPinChange={(value) => { setPin(value); setError(null); if (value) aquecerConexao(); }}
        onConfirmPinChange={(value) => { setConfirmPin(value); setError(null); }}
        onSubmit={() => void submitSensitiveAccess()}
        onForgotPassword={() => setRecoveryOpen(true)}
        onFirstAccess={startFirstAccess}
        keyringBlocked={Boolean(status?.keyring_bloqueado)}
        pinNoBanco={status?.pin_no_banco}
        onRetryKeyring={() => void refreshStatus()}
        accepted={pinAccepted}
      />

      {firstAccessOrigin && firstAccess && firstAccessProfile && bootAnimationComplete && (
        <FirstAccessBridge from={firstAccessOrigin.avatar} dialog={firstAccessOrigin.dialog} onDone={finishFirstAccessBridge} />
      )}

      {firstAccess && firstAccessProfile && bootAnimationComplete && (
        <PrimeiroAcessoWizard
          key={firstAccessProfile.id}
          profile={firstAccessProfile}
          needsCode={firstAccess.needsCode}
          recovery={firstAccess.recovery}
          pinNoBanco={status?.pin_no_banco}
          onStatusChange={(nextStatus) => {
            setStatus(nextStatus);
            setConnectionUnavailable(false);
            if (nextStatus.unlocked) unlockedSinceBootRef.current = true;
          }}
          onCancel={cancelFirstAccess}
          onFinish={(result) => void finishFirstAccess(result)}
        />
      )}

      <PasswordRecoveryDialog
        open={recoveryOpen}
        profiles={status?.profiles || []}
        onClose={() => setRecoveryOpen(false)}
        onSuccess={() => {
          setRecoveryOpen(false);
          void refreshStatus();
        }}
      />
    </SensitiveAccessContext.Provider>
  );
}

export function useSensitiveAccess() {
  const context = useContext(SensitiveAccessContext);
  if (!context) {
    throw new Error("useSensitiveAccess deve ser usado dentro de SensitiveAccessProvider");
  }

  return context;
}

export function SensitiveRoute({
  children,
  title,
  description,
  permission,
}: {
  children: ReactNode;
  title?: string;
  description?: string;
  permission?: SensitivePermission | SensitivePermission[];
}) {
  const { loading, status, ensureSensitiveAccess } = useSensitiveAccess();

  if (loading || !status) {
    return (
      <CarregandoSkeleton rotulo="Carregando página"><SkeletonPagina /></CarregandoSkeleton>
    );
  }

  if (!status.unlocked) {
    const actionLabel = status.pin_configured ? "Desbloquear acesso sensível" : "Configurar PIN sensível";
    const Icon = status.pin_configured ? ShieldAlert : ShieldOff;

    return (
      <div className="flex min-h-[60vh] items-center justify-center">
        <Card className="max-w-lg w-full">
          <CardHeader>
            <CardTitle className="flex items-center gap-2">
              <Icon className="h-5 w-5 text-status-wait" />
              {title || "Configurações protegidas"}
            </CardTitle>
            <CardDescription>
              {description || "Esta área exige desbloqueio com o PIN do acesso sensível."}
            </CardDescription>
          </CardHeader>
          <CardContent className="space-y-4">
            <div className="rounded-lg border border-status-wait/30 bg-status-wait-bg p-4 text-sm text-status-wait">
              SMTP, exclusões e alterações críticas ficam disponíveis apenas durante a sessão sensível desbloqueada.
            </div>
            <Button
              className="w-full"
              onClick={() =>
                void ensureSensitiveAccess({
                  title,
                  description,
                  permission: Array.isArray(permission) ? undefined : permission,
                })
              }
            >
              {actionLabel}
            </Button>
          </CardContent>
        </Card>
      </div>
    );
  }

  if (permission && !routeAllows(status.permissions, permission)) {
    return (
      <div className="flex min-h-[60vh] items-center justify-center">
        <Card className="max-w-lg w-full">
          <CardHeader>
            <CardTitle className="flex items-center gap-2">
              <ShieldAlert className="h-5 w-5 text-status-wait" />
              Acesso restrito
            </CardTitle>
            <CardDescription>
              O perfil ativo não possui permissão para {Array.isArray(permission) ? "acessar esta página" : permissionDescription(permission)}.
            </CardDescription>
          </CardHeader>
        </Card>
      </div>
    );
  }

  return <>{children}</>;
}

export function SensitiveAccessBadge() {
  const { status, loading, connectionUnavailable } = useSensitiveAccess();

  if (connectionUnavailable) {
    return (
      <span className="inline-flex items-center gap-1 rounded-md border border-status-wait/30 bg-status-wait-bg px-2.5 py-1 text-xs font-medium text-status-wait">
        <ShieldAlert className="h-3.5 w-3.5" />
        Banco temporariamente indisponível
      </span>
    );
  }

  if (!status || !status.active_profile_id) {
    return (
      <span className="inline-flex items-center gap-1 rounded-md border border-border bg-muted px-2.5 py-1 text-xs font-medium text-foreground">
        <ShieldAlert className="h-3.5 w-3.5" />
        {loading ? "Carregando perfis..." : status ? "Nenhum perfil configurado" : "Não foi possível verificar os perfis"}
      </span>
    );
  }

  const profileName = status.active_profile_name || "Perfil ativo";

  if (!status.pin_configured) {
    return (
      <span className="inline-flex items-center gap-1 rounded-md border border-status-wait/30 bg-status-wait-bg px-2.5 py-1 text-xs font-medium text-status-wait">
        <ShieldOff className="h-3.5 w-3.5" />
        {profileName}: {status.pin_no_banco ? "PIN não cadastrado" : "PIN não configurado neste PC"}
      </span>
    );
  }

  return status.unlocked ? (
    <span className="inline-flex items-center gap-1 rounded-md border border-status-ok/30 bg-status-ok-bg px-2.5 py-1 text-xs font-medium text-status-ok">
      <ShieldCheck className="h-3.5 w-3.5" />
      {profileName}: acesso ativo
    </span>
  ) : (
    <span className="inline-flex items-center gap-1 rounded-md border border-border bg-muted px-2.5 py-1 text-xs font-medium text-foreground">
      <ShieldAlert className="h-3.5 w-3.5" />
      {profileName}: bloqueado
    </span>
  );
}
