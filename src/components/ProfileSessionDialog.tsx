import { Fragment, useEffect, useRef, useState, type ReactNode } from "react";
import * as DialogPrimitive from "@radix-ui/react-dialog";
import { ArrowRight, KeyRound } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { ProfileAvatar } from "@/components/perfil/ProfileAvatar";
import { cn } from "@/lib/utils";
import { getAppMode, setAppMode, type AppMode } from "@/lib/app-mode";
import { needsFirstAccessHere, profileAppearance } from "@/lib/profile-appearance";
import { securityRoleLabel } from "@/lib/security-profile-labels";
import { erroPinNovo } from "@/lib/pin-rules";
import { PinLock } from "@/components/auth/PinLock";
import "@/components/auth/pin-entry.css";
import { PinCreateFields, regrasCumpridas } from "@/components/auth/PinCreateFields";
import type { SecurityProfile } from "@/types";

type ProfileDialogMode = "startup" | "selector" | "sensitive";

/** De onde sai a transição do primeiro acesso: o avatar tracejado e a janela de perfis. */
export interface FirstAccessOrigin {
  avatar: HTMLElement;
  dialog: HTMLElement | null;
}

interface ProfileSessionDialogProps {
  open: boolean;
  /**
   * Entrada obrigatória (sessão bloqueada: abertura do app, Ctrl+L, inatividade): vira a tela de
   * login inteira, sem X, sem Fechar/Cancelar, e Esc ou clique fora não a dispensam. Sem isso,
   * é a janela de troca voluntária de perfil ou de confirmação sensível, que fecha normalmente.
   */
  telaInteira?: boolean;
  mode: ProfileDialogMode;
  title: string;
  description: string;
  profiles: SecurityProfile[];
  activeProfileId?: number | null;
  unlocked: boolean;
  selectedProfileId: string;
  selectedProfile: SecurityProfile | null;
  pin: string;
  confirmPin: string;
  busy: boolean;
  error: string | null;
  /** O status falhou por conexão e está sendo tentado de novo: aviso neutro, não erro. */
  reconnecting?: boolean;
  onClose: () => void;
  onSelectProfile: (profileId: string) => void;
  onPinChange: (value: string) => void;
  onConfirmPinChange: (value: string) => void;
  onSubmit: () => void;
  onForgotPassword?: () => void;
  /** O cofre de senhas do sistema não respondeu: ninguém pode ser tratado como "sem PIN". */
  keyringBlocked?: boolean;
  pinNoBanco?: boolean;
  onRetryKeyring?: () => void;
  /**
   * Abre o fluxo do código do administrador. `recovery` = o perfil já tem PIN neste
   * computador ou no banco e a pessoa o esqueceu; sem ele, é o primeiro acesso.
   */
  onFirstAccess?: (profileId: number, recovery?: boolean, origin?: FirstAccessOrigin) => void;
  /** PIN aceito: o campo fica verde com um cadeadinho abrindo antes de a janela sair. */
  accepted?: boolean;
  /** Clique ou foco fora da janela não a fecha (voo do avatar até o primeiro acesso). */
  ignoreOutsideInteraction?: boolean;
}

/**
 * Tela "Quem está usando?": grade de perfis com avatar e, ao lado, o PIN do perfil escolhido.
 * Com a sessão bloqueada é a tela de login inteira (o casco é o do primeiro acesso,
 * `PrimeiroAcessoWizard`: fundo do app, logo no alto, conteúdo no centro, rodapé com divisória);
 * com a sessão aberta é uma janela comum. Cores só por tokens: segue o tema claro ou escuro.
 */
/**
 * Nome do perfil com quebra permitida depois de cada "_": "Orçamentista (PREPARE_QUOTES)" quebra em
 * "(PREPARE_" / "QUOTES)" e não no meio de uma palavra.
 */
export function nomeComQuebras(nome: string): ReactNode {
  const partes = nome.split("_");
  if (partes.length === 1) return nome;
  return partes.map((parte, i) => (
    <Fragment key={i}>{parte}{i < partes.length - 1 && <>_<wbr /></>}</Fragment>
  ));
}

/**
 * Rola só a lista (nunca a página nem a janela) até o cartão aparecer inteiro, como
 * `scrollIntoView({ block: "nearest" })`: se já está inteiro, nada muda. A lista precisa ser
 * `relative` para `offsetTop` contar a partir dela. Rolagem instantânea: não há movimento a reduzir.
 */
export function trazerCartaoParaAVista(lista: HTMLElement, cartao: HTMLElement, folga = 4) {
  const topo = cartao.offsetTop - folga;
  const base = cartao.offsetTop + cartao.offsetHeight + folga;
  if (topo < lista.scrollTop) lista.scrollTop = Math.max(0, topo);
  else if (base > lista.scrollTop + lista.clientHeight) lista.scrollTop = Math.min(topo, base - lista.clientHeight);
}

export function ProfileSessionDialog({
  open,
  telaInteira = false,
  mode,
  title,
  description,
  profiles,
  activeProfileId,
  unlocked,
  selectedProfileId,
  selectedProfile,
  pin,
  confirmPin,
  busy,
  error,
  reconnecting = false,
  onClose,
  onSelectProfile,
  onPinChange,
  onConfirmPinChange,
  onSubmit,
  onForgotPassword,
  onFirstAccess,
  keyringBlocked = false,
  pinNoBanco = false,
  onRetryKeyring,
  accepted = false,
  ignoreOutsideInteraction = false,
}: ProfileSessionDialogProps) {
  const isSelectorMode = mode === "selector";
  const isCurrentProfileSelected = !!selectedProfile && selectedProfile.id === activeProfileId;
  const cofreBloqueiaPerfil = (profile: SecurityProfile | null) =>
    keyringBlocked && !(pinNoBanco && profile?.pin_configured);
  const cofreBloqueiaSelecao = cofreBloqueiaPerfil(selectedProfile);
  const missingRequiredPin = !cofreBloqueiaSelecao && !!selectedProfile && needsFirstAccessHere(selectedProfile);
  const canStartFirstAccess = missingRequiredPin && !!onFirstAccess;
  const canRecoverWithCode = !!onFirstAccess && !!selectedProfile && (
    (selectedProfile.pin_configured && !cofreBloqueiaSelecao) ||
    (pinNoBanco && cofreBloqueiaSelecao && selectedProfile.pin_required)
  );
  const isAdminWithoutPin = !cofreBloqueiaSelecao && selectedProfile?.role === "ADMIN" && !selectedProfile?.pin_configured && !missingRequiredPin;
  // Com o PIN aceito, o status já mostra o perfil desbloqueado; o campo continua na tela
  // até o cadeadinho terminar de abrir.
  const shouldAskForPin = accepted || isAdminWithoutPin || (Boolean(selectedProfile?.pin_configured) && (!isSelectorMode || !isCurrentProfileSelected || !unlocked));
  // Só afirmamos "não exige PIN" quando o perfil realmente tem pin_required = false.
  const pinOptional = selectedProfile?.pin_required === false;
  const pinNaoConfigurado = pinNoBanco ? "PIN não cadastrado" : "PIN não configurado neste PC";

  const primaryActionLabel = (() => {
    if (!selectedProfile) return "Selecione um perfil";
    if (canStartFirstAccess) {
      if (selectedProfile.onboarding_pendente) return "Fazer primeiro acesso";
      // Com o PIN no banco não há ativação por computador: o código cria o PIN que vale em todos.
      return pinNoBanco ? "Criar PIN com código" : "Ativar neste computador";
    }
    if (missingRequiredPin) return pinNaoConfigurado;
    if (isAdminWithoutPin) return "Configurar PIN e continuar";
    if (mode === "startup") return "Entrar";
    if (mode === "selector") {
      return isCurrentProfileSelected
        ? (unlocked ? "Continuar com este perfil" : "Desbloquear este perfil")
        : "Trocar para este perfil";
    }
    return selectedProfile.pin_configured
      ? (isCurrentProfileSelected ? "Desbloquear perfil" : "Trocar perfil e continuar")
      : "Continuar";
  })();

  const primaryDisabled =
    !selectedProfile ||
    cofreBloqueiaSelecao ||
    (missingRequiredPin && !canStartFirstAccess) ||
    busy ||
    accepted ||
    (shouldAskForPin && pin.length < 4) ||
    (isAdminWithoutPin && erroPinNovo(pin, confirmPin) !== null);

  // Cada erro novo faz tremer o cadeado de roletes (criar PIN) ou o campo do PIN (entrar).
  const [pinKeys, setPinKeys] = useState(0);
  const [errorShakes, setErrorShakes] = useState(0);
  /** Só no login: em qual modo este computador entra (a mesma preferência de Perfil › Modo). */
  const [modoEntrada, setModoEntrada] = useState<AppMode>(() => getAppMode() ?? "standard");
  // A tela fica montada entre um bloqueio e outro: a cada abertura, parte do modo atual deste
  // computador (que pode ter mudado no app depois da última entrada). Só na abertura, para não
  // desfazer a escolha feita aqui enquanto a tela está aberta.
  useEffect(() => {
    if (open) setModoEntrada(getAppMode() ?? "standard");
  }, [open]);
  const [versao, setVersao] = useState<string | null>(null);
  useEffect(() => {
    if (mode !== "startup") return;
    let ativo = true;
    import("@tauri-apps/api/app")
      .then(({ getVersion }) => getVersion())
      .then((v) => { if (ativo) setVersao(v); })
      .catch(() => undefined);
    return () => { ativo = false; };
  }, [mode]);
  // Ao abrir, o perfil selecionado (o atual, na troca de perfil) aparece inteiro na lista, com a
  // etiqueta "Perfil atual". Espera um quadro para a lista já ter altura; o foco não muda.
  const listaPerfisRef = useRef<HTMLDivElement>(null);
  const rolouAoAbrir = useRef(false);
  useEffect(() => {
    if (!open) {
      rolouAoAbrir.current = false;
      return;
    }
    if (rolouAoAbrir.current || !selectedProfileId) return;
    // O portal do diálogo pode montar a lista um quadro depois: tenta por alguns quadros.
    let quadro = 0;
    let tentativas = 0;
    const tentar = () => {
      const lista = listaPerfisRef.current;
      const cartao = lista?.querySelector<HTMLElement>('[aria-pressed="true"]');
      if (!lista || !cartao) {
        if (++tentativas < 10) quadro = requestAnimationFrame(tentar);
        return;
      }
      rolouAoAbrir.current = true;
      trazerCartaoParaAVista(lista, cartao);
    };
    quadro = requestAnimationFrame(tentar);
    return () => cancelAnimationFrame(quadro);
  }, [open, selectedProfileId, profiles.length]);
  const previousError = useRef(error);
  useEffect(() => {
    if (error && error !== previousError.current && shouldAskForPin) setErrorShakes((n) => n + 1);
    previousError.current = error;
  }, [error, shouldAskForPin]);
  const entryState = accepted ? "pin-entry--ok" : error && errorShakes > 0
    ? cn("pin-entry--error", errorShakes % 2 ? "pin-entry--shake-a" : "pin-entry--shake-b")
    : "";
  const handlePinChange = (value: string) => {
    onPinChange(value);
    setPinKeys((n) => n + 1);
  };
  const handleConfirmPinChange = (value: string) => {
    onConfirmPinChange(value);
    setPinKeys((n) => n + 1);
  };
  const lockChecked = isAdminWithoutPin ? regrasCumpridas(pin, confirmPin) : 0;

  const handlePrimaryAction = () => {
    if (primaryDisabled || !selectedProfile) return;
    if (canStartFirstAccess) {
      // Só o primeiro acesso de um perfil novo ganha a transição; "Ativar neste computador" abre direto.
      const avatar = selectedProfile.onboarding_pendente
        ? document.querySelector<HTMLElement>(`[data-profile-avatar="${selectedProfile.id}"] .border-dashed`)
        : null;
      onFirstAccess!(selectedProfile.id, false, avatar ? { avatar, dialog: avatar.closest<HTMLElement>("[data-profile-session-card]") } : undefined);
      return;
    }
    if (mode === "startup" && modoEntrada !== getAppMode()) setAppMode(modoEntrada);
    onSubmit();
  };

  const helperText = (() => {
    if (accepted) return null;
    if (!selectedProfile) return "Escolha seu perfil para entrar.";
    if (missingRequiredPin && pinNoBanco) return "Peça ao administrador um código de acesso. O PIN que você criar vai valer em todos os computadores.";
    if (canStartFirstAccess) return selectedProfile.onboarding_pendente
      ? "Este perfil ainda não foi ativado neste computador. Tenha em mãos o código de primeiro acesso que o administrador te passou."
      : "Este perfil ainda não tem PIN neste computador. Peça um código ao administrador para ativá-lo aqui.";
    if (missingRequiredPin) return "Este perfil exige PIN. Peça a um administrador para configurá-lo neste computador em Equipe e acessos, ou use a recuperação de acesso.";
    if (isAdminWithoutPin) return "Seu perfil de administrador exige um PIN. Defina um PIN de 4 a 8 dígitos para continuar.";
    if (mode === "selector" && isCurrentProfileSelected) {
      return unlocked ? "Você já está usando este perfil. Feche agora ou continue nele." : "Informe o PIN deste perfil para desbloquear a sessão.";
    }
    if (!selectedProfile.pin_configured) {
      return pinOptional
        ? "Este perfil não exige PIN. Clique abaixo para continuar."
        : "Este perfil não tem PIN configurado neste PC. Clique abaixo para continuar.";
    }
    return null;
  })();

  // Ter apenas um perfil não significa, por si só, primeiro acesso: uma instalação
  // já usada pode continuar com apenas o administrador e um PIN já configurado.
  // A tela de criação só pode ser exibida quando o PIN está realmente pendente.
  const isFirstInstall = mode === "startup" && profiles.length === 1 && isAdminWithoutPin;
  const pinInputClass = "h-12 text-center text-xl font-semibold tracking-[0.4em]";

  const conteudo = (
    <>
          {/* Na tela inteira a marca fica no cabeçalho do casco; no cartão, só na janela. */}
          {!telaInteira && (
          <p className="mb-6 flex items-center justify-center gap-2.5" aria-hidden="true">
            <span className="inline-flex h-9 w-9 items-center justify-center rounded-xl bg-primary text-xs font-extrabold text-primary-foreground">OS</span>
            <span className="text-base font-extrabold">AutoOS</span>
          </p>
          )}
          {isFirstInstall && selectedProfile ? (
            <div className="mx-auto flex max-w-sm flex-col items-center gap-6 text-center">
              <PinLock checked={lockChecked} spin={pinKeys} shake={errorShakes} />
              <DialogHeader className="items-center text-center">
                <DialogTitle className="text-2xl font-bold tracking-tight">Bem-vindo ao AutoOS</DialogTitle>
                <DialogDescription>Crie o PIN do administrador para começar. {pinNoBanco ? "Ele vai valer em todos os computadores." : "Ele fica guardado só neste computador."}</DialogDescription>
              </DialogHeader>
              <form
                id="profile-session-pin-form"
                className="w-full space-y-4 text-left"
                onSubmit={(event) => {
                  event.preventDefault();
                  handlePrimaryAction();
                }}
              >
                <PinCreateFields
                  idPrefix="sensitive"
                  pin={pin}
                  confirmPin={confirmPin}
                  onPinChange={handlePinChange}
                  onConfirmPinChange={handleConfirmPinChange}
                  pinLabel="Criar PIN"
                  confirmLabel="Confirmar PIN"
                  inputClassName={pinInputClass}
                  autoFocus
                />
                {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
                {!error && reconnecting && (
                  <p role="status" className="text-sm text-muted-foreground">Reconectando ao banco…</p>
                )}
                <Button size="lg" type="submit" disabled={primaryDisabled} className="w-full">
                  {busy ? "Validando..." : <>Criar meu acesso e entrar <ArrowRight className="ml-2 h-4 w-4" /></>}
                </Button>
                {!telaInteira && (
                  <Button type="button" variant="ghost" className="w-full" onClick={onClose} disabled={busy}>
                    Cancelar
                  </Button>
                )}
              </form>
            </div>
          ) : (
            // Duas colunas a partir de md: à esquerda escolhe o perfil, à direita entra.
            // A janela fica baixa (cabe em 1366 × 768); abaixo de md volta a uma coluna.
            <div className="md:grid md:grid-cols-[minmax(0,1fr)_340px] md:items-stretch md:gap-6">
              <div className="md:flex md:min-w-0 md:flex-col">
              <DialogHeader className="items-center text-center md:items-start md:text-left">
                <DialogTitle className="text-[26px] font-extrabold tracking-tight">{title}</DialogTitle>
                {/* Regra 28 do redesign: sem subtítulo que explica a tela. Na entrada e na troca de perfil
                    o texto fica só para leitor de tela; na ação sensível ele diz a consequência e aparece. */}
                <DialogDescription className={cn("max-w-xl", mode !== "sensitive" && "sr-only")}>{description}</DialogDescription>
              </DialogHeader>

              {/* Duas colunas de cartões até lg: com três, em janelas de 768 a 1023 px o cartão ficava com
                  106 px e os nomes quebravam no meio da palavra. */}
              <div ref={listaPerfisRef} className="relative mt-4 flex max-h-[min(26dvh,15rem)] flex-wrap justify-center gap-3 overflow-y-auto overscroll-contain p-1 md:grid md:max-h-[min(52dvh,22rem)] md:grid-cols-2 md:content-start md:gap-2 lg:grid-cols-3">
                {profiles.map((profile) => {
                  const isSelected = String(profile.id) === selectedProfileId;
                  const isCurrent = profile.id === activeProfileId && unlocked;
                  const pendingHere = !cofreBloqueiaPerfil(profile) && needsFirstAccessHere(profile);
                  // Tracejado só para quem ainda não montou o perfil; quem já o montou em outro
                  // computador mantém o próprio avatar e só precisa ativá-lo neste.
                  const neverSetUp = pendingHere && Boolean(profile.onboarding_pendente);
                  const look = profileAppearance(profile);
                  const rotulo = neverSetUp
                    ? "Primeiro acesso"
                    : pendingHere && !pinNoBanco ? "Ativar neste computador" : securityRoleLabel(profile.role);
                  return (
                    <button
                      key={profile.id}
                      type="button"
                      aria-pressed={isSelected}
                      onClick={() => onSelectProfile(String(profile.id))}
                      className={cn(
                        "flex w-[176px] flex-col items-center gap-2 rounded-2xl border-2 px-2 pb-3 pt-3 md:w-auto transition-colors duration-rapida focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                        isSelected ? "border-primary bg-acc-soft/40" : "border-transparent hover:bg-muted",
                      )}
                    >
                      <span
                        data-profile-avatar={profile.id}
                        className="flex rounded-[28px] transition-shadow"

                      >
                        <ProfileAvatar icon={look.icon} color={look.color} size="lg" pending={neverSetUp} />
                      </span>
                      <span className="flex w-full min-w-0 flex-col items-center gap-0.5">
                        {/* Quebra só entre palavras (e depois de "_"); no máximo duas linhas, com reticências e o nome
                            inteiro no title. Quebrar no meio da palavra fica como último recurso, para uma
                            palavra maior que o cartão inteiro. */}
                        <span className="line-clamp-2 w-full break-words text-center text-[15px] font-semibold" title={profile.nome}>{nomeComQuebras(profile.nome)}</span>
                        <span className="block w-full truncate text-center text-xs text-muted-foreground" title={rotulo}>
                          {rotulo}
                        </span>
                        {isCurrent && <span className="mt-1 rounded-full bg-status-ok/15 px-2 py-0.5 text-[11px] font-medium text-status-ok">Perfil atual</span>}
                        {!cofreBloqueiaPerfil(profile) && (!pendingHere || (pinNoBanco && !neverSetUp)) && !profile.pin_configured && (
                          <span className="mt-1 block w-full truncate text-center text-[11px] text-muted-foreground">
                            {pinOptionalFor(profile) ? "Não exige PIN" : pinNaoConfigurado}
                          </span>
                        )}
                      </span>
                    </button>
                  );
                })}
              </div>
              </div>

              <div className="mt-6 flex w-full flex-col items-center gap-4 text-center md:mt-0 md:justify-center md:rounded-2xl md:bg-muted/50 md:p-5">
                {cofreBloqueiaSelecao && (
                  <div role="alert" className="flex flex-col items-center gap-2 rounded-lg border border-status-wait/40 bg-warning/10 px-4 py-3 text-sm text-status-wait">
                    <p>O cofre de senhas do sistema está bloqueado ou indisponível. Desbloqueie-o e tente de novo.</p>
                    {onRetryKeyring && (
                      <Button type="button" variant="outline" size="sm" onClick={onRetryKeyring} disabled={busy}>
                        Tentar de novo
                      </Button>
                    )}
                  </div>
                )}

                {helperText && !cofreBloqueiaSelecao && !(error && !shouldAskForPin && selectedProfile?.pin_configured) && (
                  <p className="text-sm leading-relaxed text-muted-foreground">{helperText}</p>
                )}

                {shouldAskForPin && (
                  <form
                    id="profile-session-pin-form"
                    className="flex w-full flex-col gap-3 text-left"
                    onSubmit={(event) => {
                      event.preventDefault();
                      handlePrimaryAction();
                    }}
                  >
                    {isAdminWithoutPin && (
                      <PinLock checked={lockChecked} spin={pinKeys} shake={errorShakes} className="mx-auto mb-2" />
                    )}
                    {isAdminWithoutPin ? (
                      <PinCreateFields
                        idPrefix="sensitive"
                        pin={pin}
                        confirmPin={confirmPin}
                        onPinChange={handlePinChange}
                        onConfirmPinChange={handleConfirmPinChange}
                        pinLabel="Novo PIN"
                        confirmLabel="Confirmar PIN"
                        inputClassName={pinInputClass}
                        centered
                        autoFocus
                      />
                    ) : (
                      <div className="space-y-2">
                        <Label htmlFor="sensitive-pin" className="block text-left">{selectedProfile ? `PIN de ${selectedProfile.nome.split(" ")[0]}` : "PIN do perfil"}</Label>
                        <div className={cn("pin-entry", entryState)}>
                          <Input
                            id="sensitive-pin"
                            type="password"
                            inputMode="numeric"
                            value={pin}
                            onChange={(event) => onPinChange(event.target.value.replace(/\D/g, "").slice(0, 8))}
                            placeholder="Digite o PIN"
                            aria-label="PIN do perfil"
                            autoComplete="current-password"
                            className={cn(pinInputClass, "placeholder:text-sm placeholder:font-normal placeholder:tracking-normal")}
                            autoFocus
                          />
                          {accepted && (
                            <svg viewBox="4 4 32 30" className="pin-entry__lock" aria-hidden="true" focusable="false">
                              {/* A alça é desenhada antes do corpo: as pernas entram nele e ficam escondidas. */}
                              <path className="pin-entry__shackle" d="M15.5 27 V15.5 A4.5 4.5 0 0 1 24.5 15.5 V23.5" />
                              <rect className="pin-entry__body" x="12.5" y="19" width="15" height="10.5" rx="1" />
                            </svg>
                          )}
                        </div>
                      </div>
                    )}
                  </form>
                )}

                {!shouldAskForPin && !error && selectedProfile?.pin_configured && (
                  <p className="text-sm text-status-ok">Você já está neste perfil. Use o botão abaixo para continuar sem trocar a conta atual.</p>
                )}

                {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
                {!error && reconnecting && (
                  <p role="status" className="text-sm text-muted-foreground">Reconectando ao banco…</p>
                )}

                {mode === "startup" && !canStartFirstAccess && !isAdminWithoutPin && (
                  <div className="w-full text-left">
                    <p id="modo-entrada-rotulo" className="mb-2 text-sm text-muted-foreground">Entrar no</p>
                    <div role="radiogroup" aria-labelledby="modo-entrada-rotulo" className="grid grid-cols-2 gap-1 rounded-xl bg-muted p-1">
                      {([["standard", "Modo completo", "Todas as telas"], ["counter", "Balcão", "Tela de toque"]] as const).map(([valor, rotulo, detalhe]) => (
                        <button
                          key={valor}
                          type="button"
                          role="radio"
                          aria-checked={modoEntrada === valor}
                          onClick={() => setModoEntrada(valor)}
                          className={cn(
                            "flex min-h-12 flex-col items-center justify-center rounded-lg px-3 py-1.5 text-sm font-semibold transition-colors duration-rapida focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                            modoEntrada === valor ? "bg-card text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
                          )}
                        >
                          {rotulo}
                          <span className="text-xs font-normal text-muted-foreground">{detalhe}</span>
                        </button>
                      ))}
                    </div>
                  </div>
                )}

                {/* Na coluna estreita (md+, 300 px úteis) o botão fica sozinho na linha: ao lado de "Cancelar",
                    rótulos como "Criar PIN com código" encostavam na borda do botão. */}
                <div className="flex w-full flex-col-reverse items-stretch justify-center gap-2 sm:flex-row md:flex-col-reverse">
                  {/* Na tela de login não há como sair sem entrar: nem Cancelar, nem Fechar. */}
                  {!telaInteira && (
                    <Button variant="ghost" type="button" onClick={onClose} disabled={busy}>{mode === "startup" ? "Cancelar" : "Fechar"}</Button>
                  )}
                  <Button
                    type={shouldAskForPin ? "submit" : "button"}
                    form={shouldAskForPin ? "profile-session-pin-form" : undefined}
                    onClick={shouldAskForPin ? undefined : handlePrimaryAction}
                    disabled={primaryDisabled}
                    className="h-12 min-w-[200px] flex-1 text-base md:min-w-0 md:flex-none"
                  >
                    {canStartFirstAccess && <KeyRound className="mr-2 h-4 w-4" />}
                    {busy ? "Validando..." : primaryActionLabel}
                  </Button>
                </div>

                {(canRecoverWithCode || (onForgotPassword && (mode !== "selector" || telaInteira))) && (
                  <div className="flex w-full flex-wrap items-center justify-between gap-x-4 gap-y-1 md:flex-col md:items-start">
                    {canRecoverWithCode && selectedProfile && (
                      <Button variant="link" type="button" onClick={() => onFirstAccess!(selectedProfile.id, true)} className="h-auto whitespace-normal px-0 text-left text-sm text-primary">
                        Esqueci meu PIN: tenho um código do administrador
                      </Button>
                    )}
                    {onForgotPassword && (mode !== "selector" || telaInteira) && (
                      <Button variant="link" type="button" onClick={onForgotPassword} className="h-auto px-0 text-sm text-primary">
                        Esqueci minha senha
                      </Button>
                    )}
                  </div>
                )}
              </div>
            </div>
          )}
          {!telaInteira && mode === "startup" && versao && (
            <p className="mt-6 text-center text-xs text-muted-foreground">Versão {versao} · banco conectado</p>
          )}
            </>
  );

  if (telaInteira) {
    // Tela de login: o mesmo casco do primeiro acesso (PrimeiroAcessoWizard), com o cartão do login
    // de sempre no centro. Continua um diálogo modal do Radix só pela mecânica: foco preso aqui,
    // o app por trás fica escondido do leitor de tela e os atalhos globais não disparam (eles
    // param com um [role=dialog] aberto). Sem sobreposição: a própria tela cobre a janela.
    return (
      <DialogPrimitive.Root
        open={open}
        onOpenChange={(nextOpen) => {
          // Só o Esc do voo do avatar (primeiro acesso) chega aqui: ele volta para esta tela.
          if (!nextOpen && ignoreOutsideInteraction) onClose();
        }}
      >
        <DialogPrimitive.Portal>
          <DialogPrimitive.Content
            data-login-tela-inteira=""
            className="fixed inset-0 z-50 flex flex-col bg-background text-foreground outline-none duration-lenta data-[state=open]:animate-in data-[state=open]:fade-in-0"
            onEscapeKeyDown={(event) => {
              if (!ignoreOutsideInteraction) event.preventDefault();
            }}
            onPointerDownOutside={(event) => event.preventDefault()}
            onInteractOutside={(event) => event.preventDefault()}
          >
            <div className="w-full shrink-0 px-6 pt-6 sm:px-10 lg:px-14">
              <div className="flex items-center gap-junto">
                <img src="/logo-tag-trasparente.svg" alt="" className="h-7 w-auto" />
                <span className="text-lg font-bold">AutoOS</span>
              </div>
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto">
              <div className="mx-auto flex min-h-full w-full max-w-[640px] flex-col justify-center px-3 py-6 sm:px-6 md:max-w-[968px]">
                <div
                  data-profile-session-card=""
                  className="w-full overflow-hidden rounded-2xl border bg-card px-6 py-8 text-foreground shadow-[0_12px_40px_hsl(var(--foreground)/0.08)] sm:px-8"
                >
                  {conteudo}
                </div>
              </div>
            </div>
            {mode === "startup" && versao && (
              <div className="shrink-0 border-t border-border">
                <p className="px-6 py-4 text-center text-xs text-muted-foreground">Versão {versao} · banco conectado</p>
              </div>
            )}
          </DialogPrimitive.Content>
        </DialogPrimitive.Portal>
      </DialogPrimitive.Root>
    );
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose();
      }}
    >
      <DialogContent
        data-profile-session-card=""
        // Na abertura do app com a sessão já aberta (recarga da janela) a escolha continua sobre o
        // fundo claro do app, sem o escurecido de janela.
        overlayClassName={mode === "startup" ? "bg-background" : undefined}
        className={cn(
          "max-w-[640px] gap-0 overflow-hidden rounded-2xl bg-card p-0 text-foreground md:max-w-[920px]",
          mode === "startup" && "shadow-[0_12px_40px_hsl(var(--foreground)/0.08)]",
        )}
        onPointerDownOutside={(event) => {
          if (ignoreOutsideInteraction) event.preventDefault();
        }}
        onInteractOutside={(event) => {
          if (ignoreOutsideInteraction) event.preventDefault();
        }}
      >
        <div className="max-h-[90vh] overflow-y-auto px-6 py-8 sm:px-8">
          {conteudo}
        </div>
      </DialogContent>
    </Dialog>
  );
}

// Só afirmamos "não exige PIN" quando o perfil realmente tem pin_required = false.
function pinOptionalFor(profile: SecurityProfile) {
  return profile.pin_required === false && profile.role !== "ADMIN";
}
