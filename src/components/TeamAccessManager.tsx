import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { Link, useInRouterContext } from "react-router-dom";
import { KeyRound, Pencil, Plus, Search, UserCheck, UserX } from "lucide-react";
import { cn } from "@/lib/utils";
import { DetalhesEventoAuditoria } from "@/components/DetalhesEventoAuditoria";
import { rotuloEventoAuditoria } from "@/lib/eventos-auditoria";
import { formatDateTimeSalvador, parseDbTimestampUtc } from "@/lib/date-utils";
import { securityPermissionLabel } from "@/lib/security-profile-labels";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogBody,
  DialogFooter,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { EstadoVazio } from "@/components/ui/estado-vazio";
import { Label } from "@/components/ui/label";
import { Checkbox } from "@/components/ui/checkbox";
import { erroEmailProfissional } from "@/lib/email-profissional";
import { ProfilePermissions } from "@/components/ProfilePermissions";
import { CreateProfileCard } from "@/components/CreateProfileCard";
import { AccessCodeCard } from "@/components/perfil/AccessCodeCard";
import { ProfileAvatar } from "@/components/perfil/ProfileAvatar";
import { profileAppearance } from "@/lib/profile-appearance";
import { newPermissions } from "@/lib/tour-steps";
import { cacheDaEquipe, invalidarEquipe } from "@/lib/equipe-cache";
import { SensitiveAccessService } from "@/lib/sensitive-access";
import { mensagemVisivelAoOperador } from "@/lib/operator-errors";
import { MENSAGEM_TRAVA_056, perfilCompativel056 } from "@/lib/compatibilidade-056";
import { PROFILE_PRESETS } from "@/lib/profile-presets";
import { securityRoleLabel } from "@/lib/security-profile-labels";
import { SENSITIVE_PERMISSIONS, type CodigoPrimeiroAcesso, type SecurityAuditEvent, type SecurityProfile, type SensitivePermission } from "@/types";
import { CarregandoSkeleton, Skeleton, SkeletonLista } from "@/components/ui/skeleton";

type Action = "edit" | "code" | "deactivate" | "reactivate";

function memberStatus(profile: SecurityProfile): { label: string; className: string } {
  if (!profile.ativo) return { label: "Inativo", className: "bg-muted text-muted-foreground" };
  if (profile.onboarding_pendente) {
    return { label: "Aguardando 1º acesso", className: "bg-warning/15 text-status-wait" };
  }
  if (profile.tour_permissoes_vistas && newPermissions(profile.permissions, profile.tour_permissoes_vistas).length > 0) {
    return { label: "Vê novidades no próximo acesso", className: "bg-primary/10 text-primary" };
  }
  return { label: "Ativo", className: "bg-status-ok/15 text-status-ok" };
}
const TOTAL_PERMISSOES = Object.keys(SENSITIVE_PERMISSIONS).length;

function situacaoDoPin(profile: SecurityProfile, pinNoBanco: boolean): { titulo: string; detalhe: string; classe: string } | null {
  if (!profile.ativo) return { titulo: "Inativo", detalhe: "Não aparece na lista de acesso.", classe: "bg-muted text-muted-foreground" };
  if (profile.onboarding_pendente) return { titulo: "Ainda não fez o primeiro acesso", detalhe: "Gere um código para a pessoa entrar.", classe: "bg-muted text-foreground" };
  if (pinNoBanco) {
    return profile.pin_configured
      ? { titulo: "PIN cadastrado", detalhe: "A pessoa usa o próprio PIN.", classe: "bg-status-ok-bg text-status-ok" }
      : { titulo: "Sem PIN cadastrado", detalhe: "Gere um código para a pessoa criar o PIN.", classe: "bg-status-wait-bg text-status-wait" };
  }
  if (profile.pin_configured) return { titulo: "PIN neste computador", detalhe: "Criado pela própria pessoa.", classe: "bg-status-ok-bg text-status-ok" };
  return { titulo: "Sem PIN neste computador", detalhe: "Usa outro PC. Para entrar aqui, gere um código.", classe: "bg-status-wait-bg text-status-wait" };
}

/** Últimos eventos de segurança, ao lado da equipe; "Ver tudo" leva à auditoria completa. */
function AuditoriaRecente({ eventos, falhou }: { eventos: SecurityAuditEvent[] | null; falhou: boolean }) {
  const dentroDoRoteador = useInRouterContext();
  return (
    <section aria-labelledby="auditoria-recente-titulo" className="self-start rounded-2xl border bg-card p-5">
      <div className="flex items-center justify-between gap-3">
        <h2 id="auditoria-recente-titulo" className="text-base font-bold">Auditoria recente</h2>
        {dentroDoRoteador && (
          <Link to="/configuracoes?aba=observabilidade" className="text-sm font-semibold text-primary hover:underline">Ver tudo</Link>
        )}
      </div>
      {falhou ? (
        <p className="mt-3 text-sm text-muted-foreground">Não foi possível carregar a auditoria.</p>
      ) : eventos == null ? (
        <CarregandoSkeleton rotulo="Carregando auditoria" className="mt-3"><SkeletonLista itens={3} compacta /></CarregandoSkeleton>
      ) : eventos.length === 0 ? (
        <p className="mt-3 text-sm text-muted-foreground">Nenhum evento ainda.</p>
      ) : (
        <ul className="mt-2 divide-y">
          {eventos.map((evento) => (
            <li key={evento.id} className="flex gap-3 py-2.5">
              <span aria-hidden="true" className={cn("mt-1.5 h-2 w-2 shrink-0 rounded-full", evento.success ? "bg-primary" : "bg-status-bad")} />
              <div className="min-w-0">
                <span className="block text-sm font-semibold">{rotuloEventoAuditoria(evento.event_type)}</span>
                <span className="block text-xs text-muted-foreground">
                  {evento.profile_name || "Sistema"}
                  {evento.created_at ? ` · ${formatDateTimeSalvador(parseDbTimestampUtc(evento.created_at), "")}` : ""}
                </span>
                <DetalhesEventoAuditoria evento={evento} />
              </div>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

export function TeamAccessManager({
  activeProfileId,
  onChanged,
  sessao = null,
  perfisIniciais,
  pinNoBanco = false,
}: {
  activeProfileId?: number | null;
  onChanged: () => Promise<void>;
  sessao?: string | null;
  perfisIniciais?: SecurityProfile[];
  pinNoBanco?: boolean;
}) {
  const [catalogo, setCatalogo] = useState(() => cacheDaEquipe(sessao)?.perfis ?? null);
  const [eventos, setEventos] = useState(() => cacheDaEquipe(sessao)?.auditoria ?? null);
  const [falhouAuditoria, setFalhouAuditoria] = useState(false);
  const leitura = useRef<{ load: () => Promise<void>; atualizar: (proprioPerfil?: boolean) => Promise<void> } | null>(null);
  const profiles = catalogo ?? perfisIniciais ?? [];
  const catalogReady = catalogo !== null;
  const [listaInvalidada, setListaInvalidada] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [includeInactive, setIncludeInactive] = useState(false);
  const [selection, setSelection] = useState<{
    profile: SecurityProfile;
    action: Action;
  } | null>(null);
  const [name, setName] = useState("");
  const [email, setEmail] = useState("");
  const [atendeTecnico, setAtendeTecnico] = useState(false);
  const [role, setRole] = useState("CUSTOM");
  const [permissions, setPermissions] = useState<SensitivePermission[]>([]);
  const [adminPin, setAdminPin] = useState("");
  const [issuedCode, setIssuedCode] = useState<CodigoPrimeiroAcesso | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [criando, setCriando] = useState(false);
  const [perfisDoDialogo, setPerfisDoDialogo] = useState<SecurityProfile[] | null>(null);
  const [criandoBusy, setCriandoBusy] = useState(false);
  const criandoRef = useRef(false);

  useEffect(() => {
    const cache = cacheDaEquipe(sessao);
    let ativo = true;
    let pedido = 0;
    let pedidoAuditoria = 0;

    async function load(segundoPlano = false) {
      if (!ativo || (sessao !== null && (!cache || cacheDaEquipe(sessao) !== cache))) return;
      const id = ++pedido;
      const mesmaSessao = () => ativo && cacheDaEquipe(sessao) === cache;
      const atual = () => id === pedido && mesmaSessao();
      setLoadError(null);
      if (segundoPlano) {
        // Invalidação ao vivo só sinaliza que há lista completa para recarregar: o catálogo
        // atual continua na tela (com "Novo perfil" e inativos) até o usuário pedir a atualização.
        setListaInvalidada(true);
        return;
      }
      setListaInvalidada(false);
      const idAuditoria = ++pedidoAuditoria;
      const auditoriaAtual = () => idAuditoria === pedidoAuditoria && mesmaSessao();
      setFalhouAuditoria(false);

      void Promise.resolve()
        .then(() => auditoriaAtual() ? SensitiveAccessService.listAuditEvents(6) : undefined)
        .then((lista) => {
          if (!auditoriaAtual()) return;
          const eventos = lista ?? [];
          if (cache) cache.auditoria = eventos;
          setEventos(eventos);
        })
        .catch(() => {
          if (!auditoriaAtual()) return;
          if (cache) cache.auditoria = undefined;
          setEventos(null);
          setFalhouAuditoria(true);
        });

      try {
        const lista = await SensitiveAccessService.listProfiles(true);
        if (!atual()) return;
        if (cache) cache.perfis = lista;
        setCatalogo(lista);
      } catch {
        if (!atual()) return;
        if (cache) cache.perfis = undefined;
        setCatalogo(null);
        setLoadError("Não foi possível carregar a equipe. Tente novamente.");
      }
    }

    async function atualizar(proprioPerfil?: boolean) {
      if (proprioPerfil) {
        // A autorização pode ter mudado. Invalida a leitura em curso antes de consultar a sessão.
        pedido++;
        pedidoAuditoria++;
        if (cache) {
          cache.perfis = undefined;
          cache.auditoria = undefined;
        }
        await onChanged();
      }
      if (cache) await invalidarEquipe(cache);
      else await load();
    }

    leitura.current = { load, atualizar };
    cache?.recargas.add(load);
    void load();
    return () => {
      ativo = false;
      cache?.recargas.delete(load);
      leitura.current = null;
    };
  }, [sessao, onChanged]);
  function open(profile: SecurityProfile, action: Action) {
    setSelection({ profile, action });
    setName(profile.nome);
    setEmail(profile.email_profissional ?? "");
    setAtendeTecnico(Boolean(profile.atende_tecnico));
    setRole(profile.role);
    setPermissions([...profile.permissions]);
    setAdminPin("");
    setIssuedCode(null);
    setError(null);
    setNotice(null);
  }
  function close() {
    setSelection(null);
    setAdminPin("");
    setIssuedCode(null);
    setError(null);
  }
  async function submit(event: React.FormEvent) {
    event.preventDefault();
    if (!selection || busy) return;
    const { profile, action } = selection;
    if (action === "edit" && name.trim().length < 3) {
      setError("Informe um nome com pelo menos 3 caracteres.");
      return;
    }
    if (action === "edit") {
      const erroEmail = erroEmailProfissional(email);
      if (erroEmail) {
        setError(erroEmail);
        return;
      }
    }
    if (action === "edit") {
      const compat = perfilCompativel056(role, permissions);
      if (!compat.ok) {
        setError(compat.motivo ?? "Perfil incompatível com a versão 0.5.6.");
        return;
      }
    }
    if (action === "reactivate") {
      const compat = perfilCompativel056(profile.role, profile.permissions);
      if (!compat.ok) {
        setError(MENSAGEM_TRAVA_056);
        return;
      }
    }
    if (
      (action === "edit" || action === "code") &&
      !/^\d{4,8}$/.test(adminPin)
    ) {
      setError("Informe seu PIN para autorizar a alteração.");
      return;
    }
    const atualizar = leitura.current?.atualizar;
    setBusy(true);
    setError(null);
    try {
      if (action === "edit")
        await SensitiveAccessService.updateProfile(
          profile.id,
          { nome: name.trim(), role, permissions, email_profissional: email.trim(), atende_tecnico: atendeTecnico },
          adminPin,
        );
      if (action === "code") {
        setIssuedCode(await SensitiveAccessService.issueAccessCode(profile.id, adminPin));
        setAdminPin("");
        await atualizar?.();
        return;
      }
      if (action === "deactivate")
        await SensitiveAccessService.deactivateProfile(profile.id);
      if (action === "reactivate")
        await SensitiveAccessService.reactivateProfile(profile.id);
      close();
      const successMessage = action === "edit" ? `Acesso de ${name.trim()} atualizado com sucesso.`
        : action === "deactivate" ? `Acesso de ${profile.nome} desativado com sucesso.`
        : `Acesso de ${profile.nome} reativado com sucesso.`;
      setNotice(successMessage);
      toast.success(successMessage);
      // If the manager changed their own access, refresh auth before making another privileged call.
      const proprioPerfil = profile.id === activeProfileId;
      await atualizar?.(proprioPerfil);
      if (!proprioPerfil) await onChanged();
    } catch (cause) {
      const message = cause instanceof Error ? cause.message : String(cause);
      setError(mensagemVisivelAoOperador(message) ?? message);
    } finally {
      setBusy(false);
    }
  }
  const visible = profiles.filter(
    (profile) =>
      (includeInactive || profile.ativo) &&
      `${profile.nome} ${securityRoleLabel(profile.role)}`
        .toLocaleLowerCase("pt-BR")
        .includes(search.toLocaleLowerCase("pt-BR")),
  );
  const actionTitle =
    selection?.action === "code"
      ? "Novo código de primeiro acesso"
      : selection?.action === "deactivate"
        ? "Desativar colaborador"
        : selection?.action === "reactivate"
          ? "Reativar colaborador"
          : "Editar acesso";

  const atualizarAposCriacao = leitura.current?.atualizar;
  const ativos = profiles.filter((profile) => profile.ativo).length;

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-3">
        <div className="relative min-w-[14rem] flex-1 sm:max-w-sm">
          <Search className="absolute left-3.5 top-1/2 h-4 w-4 -translate-y-1/2 text-muted-foreground" />
          <Input
            aria-label="Buscar colaborador"
            className="h-11 bg-muted pl-10 md:h-10"
            placeholder="Buscar pessoa ou função"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
          />
        </div>
        <label className="flex min-h-11 items-center gap-2 text-sm text-muted-foreground md:min-h-0">
          <input
            type="checkbox"
            checked={includeInactive}
            onChange={(event) => {
              setIncludeInactive(event.target.checked);
              if (event.target.checked && listaInvalidada) void leitura.current?.load();
            }}
          />{" "}
          Mostrar inativos
        </label>
        <span className="text-sm text-muted-foreground">{ativos} {ativos === 1 ? "ativo" : "ativos"}</span>
        {listaInvalidada && (
          <Button variant="outline" onClick={() => void leitura.current?.load()}>
            Atualizar lista completa
          </Button>
        )}
        {catalogReady && (
          <Button className="ml-auto h-10" onClick={() => {
            setPerfisDoDialogo(profiles);
            criandoRef.current = true;
            setCriando(true);
          }}>
            <Plus className="mr-1.5 h-4 w-4" /> Novo perfil
          </Button>
        )}
      </div>
      {notice && (
        <p role="status" className="rounded-xl border border-status-ok/30 bg-status-ok-bg p-4 text-sm text-status-ok">
          {notice}
        </p>
      )}
      <div className="grid grid-cols-[minmax(0,1fr)] gap-4 xl:grid-cols-[minmax(0,1fr)_380px]">
        {loadError ? (
          <div role="alert" className="flex items-center justify-between gap-3 rounded-2xl border p-4 text-sm">
            <p>{loadError}</p>
            <Button variant="outline" onClick={() => void leitura.current?.load()}>
              Tentar novamente
            </Button>
          </div>
        ) : !catalogReady && profiles.length === 0 ? (
          <CarregandoSkeleton rotulo="Carregando equipe" className="grid content-start gap-4 md:grid-cols-2">
            {Array.from({ length: 4 }, (_, i) => (
              <div key={i} className="space-y-3 rounded-2xl border p-5"><SkeletonLista itens={1} /><Skeleton className="h-3 w-2/3" /></div>
            ))}
          </CarregandoSkeleton>
        ) : (
          <div role="list" aria-label="Colaboradores" className="grid content-start gap-4 md:grid-cols-2">
            {visible.length === 0 && (
              <EstadoVazio
                className="rounded-2xl border p-6 md:col-span-2"
                titulo="Nenhum colaborador encontrado."
                filtrado={Boolean(search.trim())}
                tituloFiltrado="Nenhum colaborador com essa busca."
                rotuloLimpar="Limpar busca"
                onLimpar={() => setSearch("")}
              />
            )}
            {visible.map((profile) => {
              const situacao = situacaoDoPin(profile, pinNoBanco);
              const permissoes = profile.permissions;
              return (
                <div role="listitem" key={profile.id} className={cn("flex flex-col gap-4 rounded-2xl border bg-card p-5", !profile.ativo && "bg-muted/40")}>
                  <div className="flex items-start gap-3">
                    <ProfileAvatar
                      icon={profileAppearance(profile).icon}
                      color={profileAppearance(profile).color}
                      pending={profile.onboarding_pendente}
                    />
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="font-bold [overflow-wrap:anywhere]">{profile.nome}</span>
                        {profile.id === activeProfileId && <Badge variant="secondary">Você</Badge>}
                      </div>
                      <p className="text-sm text-muted-foreground">
                        {securityRoleLabel(profile.role)}
                        {/* A função Técnico já diz que atende; só fala da marca quando ela foge da função. */}
                        {profile.atende_tecnico && profile.role !== "TECNICO" && " · atende OS"}
                        {!profile.atende_tecnico && profile.role === "TECNICO" && " · fora das OS"}
                        {memberStatus(profile).label !== "Ativo" && (
                          <>
                            {" · "}
                            <span className={cn("font-semibold", memberStatus(profile).className.includes("text-status-wait") ? "text-status-wait" : memberStatus(profile).className.includes("text-primary") ? "text-primary" : "")}>
                              {memberStatus(profile).label}
                            </span>
                          </>
                        )}
                      </p>
                      {profile.email_profissional ? (
                        <p className="truncate text-xs text-muted-foreground" title={profile.email_profissional}>{profile.email_profissional}</p>
                      ) : (
                        <p className="text-xs font-semibold text-status-wait">Sem e-mail profissional: edite para completar</p>
                      )}
                    </div>
                  </div>
                  {situacao && (
                    <div className={cn("rounded-xl px-4 py-3 text-sm", situacao.classe)}>
                      <p className="font-semibold">{situacao.titulo}</p>
                      <p className="text-xs opacity-90">{situacao.detalhe}</p>
                    </div>
                  )}
                  <div>
                    <p className="text-[11px] font-bold uppercase tracking-[0.06em] text-muted-foreground">
                      Pode · {permissoes.length} de {TOTAL_PERMISSOES}
                    </p>
                    {permissoes.length === 0 ? (
                      <p className="mt-2 text-sm text-muted-foreground">Só as telas do dia a dia.</p>
                    ) : (
                      <ul className="mt-2 flex flex-wrap gap-1.5">
                        {permissoes.slice(0, 4).map((permissao) => (
                          <li key={permissao} className="rounded-lg bg-muted px-2.5 py-1 text-xs font-medium first-letter:uppercase">
                            {securityPermissionLabel(permissao)}
                          </li>
                        ))}
                        {permissoes.length > 4 && (
                          <li className="rounded-lg bg-muted px-2.5 py-1 text-xs font-medium" title={permissoes.slice(4).map(securityPermissionLabel).join(", ")}>
                            +{permissoes.length - 4}
                          </li>
                        )}
                      </ul>
                    )}
                  </div>
                  {/* Ações no rodapé do cartão: o nome fica com a largura toda; atalhos repetidos em tom suave. */}
                  <div className="mt-auto flex flex-wrap gap-2">
                    {profile.ativo && (
                      <>
                        <Button
                          variant={profile.onboarding_pendente || !profile.pin_configured ? "outline" : "soft"}
                          className="h-11 flex-1 md:h-9"
                          onClick={() => open(profile, "edit")}
                        >
                          <Pencil className="mr-2 h-3.5 w-3.5" />
                          Editar
                        </Button>
                        <Button
                          variant={profile.onboarding_pendente || !profile.pin_configured ? "soft" : "outline"}
                          className="h-11 flex-1 md:h-9"
                          onClick={() => open(profile, "code")}
                        >
                          <KeyRound className="mr-2 h-3.5 w-3.5" />
                          Novo código
                        </Button>
                      </>
                    )}
                    <Button
                      variant="outline"
                      size="sm"
                      title={profile.ativo ? `Desativar o acesso de ${profile.nome}` : `Reativar o acesso de ${profile.nome}`}
                      className={cn(
                        "h-11 shrink-0 gap-2 px-3 text-[13px] font-semibold md:h-9",
                        profile.ativo
                          ? "border-destructive/30 text-destructive hover:border-destructive/50 hover:bg-destructive/10 hover:text-destructive"
                          : "border-status-ok/30 text-status-ok hover:bg-status-ok-bg hover:text-status-ok",
                      )}
                      onClick={() => open(profile, profile.ativo ? "deactivate" : "reactivate")}
                    >
                      {profile.ativo ? <UserX className="h-3.5 w-3.5" aria-hidden="true" /> : <UserCheck className="h-3.5 w-3.5" aria-hidden="true" />}
                      {profile.ativo ? "Desativar" : "Reativar"}
                    </Button>
                  </div>
                </div>
              );
            })}
          </div>
        )}
        <AuditoriaRecente eventos={eventos} falhou={falhouAuditoria} />
      </div>
      <Dialog
        open={criando}
        onOpenChange={(aberto) => {
          if (!aberto && criandoBusy) return;
          if (aberto) setPerfisDoDialogo(profiles);
          criandoRef.current = aberto;
          setCriando(aberto);
          if (!aberto) {
            setCriandoBusy(false);
            setPerfisDoDialogo(null);
          }
        }}
      >
        <DialogContent
          tamanho="g"
          onPointerDownOutside={(evento) => {
            if (criandoBusy) evento.preventDefault();
          }}
          onEscapeKeyDown={(evento) => {
            if (criandoBusy) evento.preventDefault();
          }}
        >
          <DialogHeader className="sr-only">
            <DialogTitle>Novo perfil</DialogTitle>
            <DialogDescription>Cadastrar uma pessoa da equipe.</DialogDescription>
          </DialogHeader>
          <DialogBody>
            {criando && perfisDoDialogo && (
              <CreateProfileCard
                profiles={perfisDoDialogo}
                onBusyChange={setCriandoBusy}
                onCreated={async () => {
                  await atualizarAposCriacao?.();
                  await onChanged();
                }}
              />
            )}
          </DialogBody>
        </DialogContent>
      </Dialog>
      <Dialog
        open={!!selection}
        onOpenChange={(value) => {
          if (!value && !busy) close();
        }}
      >
        <DialogContent tamanho="g">
          <DialogHeader>
            <DialogTitle>{actionTitle}</DialogTitle>
            <DialogDescription>
              {selection?.profile.nome}.{" "}
              {selection?.action === "code"
                ? "Para outro computador ou PIN esquecido. O código anterior deixa de valer."
                : "Confira os dados antes de confirmar."}
            </DialogDescription>
          </DialogHeader>
          <form noValidate onChange={() => setError(null)} onSubmit={(event) => void submit(event)} className="flex min-h-0 flex-1 flex-col">
            <DialogBody className="space-y-5">
            {selection?.action === "edit" && (
              <>
                <div className="space-y-2">
                  <Label htmlFor="team-name">Nome do colaborador</Label>
                  <Input
                    id="team-name"
                    value={name}
                    onChange={(event) => setName(event.target.value)}
                    disabled={busy}
                    maxLength={80}
                  />
                </div>
                <div className="space-y-2">
                  <Label htmlFor="team-email">E-mail profissional</Label>
                  <Input
                    id="team-email"
                    type="email"
                    autoComplete="off"
                    value={email}
                    onChange={(event) => setEmail(event.target.value)}
                    disabled={busy}
                    maxLength={254}
                    placeholder="nome@empresa.com.br"
                  />
                </div>
                <label className="flex items-center gap-2 text-sm">
                  <Checkbox checked={atendeTecnico} onCheckedChange={(valor) => setAtendeTecnico(valor === true)} disabled={busy} />
                  Faz atendimento técnico (aparece como técnico nas OS)
                </label>
                <div className="space-y-2">
                  <Label htmlFor="team-role">Função</Label>
                  <select
                    id="team-role"
                    value={role}
                    disabled={busy}
                    onChange={(event) => {
                      const preset = PROFILE_PRESETS.find(
                        (item) => item.role === event.target.value,
                      )!;
                      setRole(preset.role);
                      setPermissions([...preset.permissions]);
                    }}
                    className="h-10 w-full rounded-md border bg-background px-3 text-sm"
                  >
                    {!PROFILE_PRESETS.some((item) => item.role === role) && (
                      <option value={role}>{securityRoleLabel(role)}</option>
                    )}
                    {PROFILE_PRESETS.map((item) => (
                      <option key={item.role} value={item.role} disabled={!item.disponivel && item.role !== role} title={item.motivoIndisponivel}>
                        {item.label}
                        {!item.disponivel ? " (indisponível)" : ""}
                      </option>
                    ))}
                  </select>
                </div>
                <ProfilePermissions
                  permissions={permissions}
                  onChange={(next) => {
                    setRole("CUSTOM");
                    setPermissions(next);
                  }}
                  disabled={busy || role === "ADMIN"}
                  role={role}
                />
              </>
            )}
            {issuedCode && <AccessCodeCard code={issuedCode} />}
            {!issuedCode && (selection?.action === "edit" || selection?.action === "code") && (
              <div className="space-y-2">
                <Label htmlFor="team-admin-pin">Seu PIN de administrador</Label>
                <Input
                  id="team-admin-pin"
                  type="password"
                  inputMode="numeric"
                  autoComplete="current-password"
                  value={adminPin}
                  onChange={(event) =>
                    setAdminPin(
                      event.target.value.replace(/\D/g, "").slice(0, 8),
                    )
                  }
                  disabled={busy}
                />
              </div>
            )}
            {selection?.action === "deactivate" && (
              <p className="rounded-lg border border-status-wait/40 bg-warning/5 p-4 text-sm">
                Este colaborador ficará impedido de entrar. O histórico será
                preservado e você poderá reativá-lo depois.
                {selection.profile.id === activeProfileId &&
                  " Você está desativando seu próprio acesso e sua sessão será bloqueada."}
              </p>
            )}
            {selection?.action === "reactivate" && (
              <p className="text-sm text-muted-foreground">
                O colaborador voltará a aparecer na lista de acesso, com as
                permissões anteriores.
              </p>
            )}
            {error && (
              <p role="alert" className="text-sm text-destructive">
                {error}
              </p>
            )}
            </DialogBody>
            <DialogFooter>
              {issuedCode ? (
                <Button type="button" onClick={close}>Concluir</Button>
              ) : (
              <>
              <Button
                type="button"
                variant="outline"
                disabled={busy}
                onClick={close}
              >
                Cancelar
              </Button>
              <Button
                type="submit"
                disabled={busy}
                variant={
                  selection?.action === "deactivate" ? "destructive" : "default"
                }
              >
                {busy ? "Salvando..." : selection?.action === "code" ? "Gerar código" : "Confirmar alteração"}
              </Button>
              </>
              )}
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </div>
  );
}
