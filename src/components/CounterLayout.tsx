import { createContext, Suspense, useCallback, useContext, useState } from "react";
import { Lock } from "lucide-react";
import { useNavigate, Outlet } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import { useAtalhosGlobais } from "@/hooks/useAtalhosGlobais";
import { EscopoAvisoAoSair, useAvisoAoSair } from "@/hooks/useAvisoAoSair";
import { setAppMode, type AppMode } from "@/lib/app-mode";
import { CarregandoSkeleton, SkeletonPagina } from "@/components/ui/skeleton";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";

interface CounterSessionValue { reset: () => void; resetKey: number; }
const CounterSessionContext = createContext<CounterSessionValue | null>(null);

export function useCounterSession() {
  const context = useContext(CounterSessionContext);
  if (!context) throw new Error("useCounterSession deve ser usado dentro de CounterLayout");
  return context;
}

/** "Quarta, 11 de novembro" no fuso de Salvador. */
function dataDeHoje(): string {
  const texto = new Date().toLocaleDateString("pt-BR", { weekday: "long", day: "numeric", month: "long", timeZone: "America/Bahia" });
  const semFeira = texto.replace("-feira", "");
  return semFeira.charAt(0).toUpperCase() + semFeira.slice(1);
}

function iniciais(nome?: string | null): string {
  const partes = (nome ?? "").trim().split(/\s+/).filter(Boolean);
  if (partes.length === 0) return "?";
  return (partes.length === 1 ? partes[0].slice(0, 2) : partes[0][0] + partes[partes.length - 1][0]).toUpperCase();
}

export function CounterLayout({ onChangeMode }: { onChangeMode: (mode: AppMode) => void }) {
  const navigate = useNavigate();
  const { status, lockSensitiveAccess, openProfileSelector } = useSensitiveAccess();
  useAtalhosGlobais({
    barraAbreBusca: false,
    bloquear: () => { if (status?.unlocked) void lockSensitiveAccess(); },
  });
  const [resetKey, setResetKey] = useState(0);
  const reset = useCallback(() => {
    setResetKey((key) => key + 1);
    navigate("/balcao");
  }, [navigate]);
  // Um só aviso para o balcão: a entrada pela metade (QuickEntry) informa o que não foi salvo, e
  // as saídas do cabeçalho perguntam antes de perdê-la. Trocar de operador com a entrada pela
  // metade descarta a entrada (depois de "Sair sem salvar"): o próximo não herda o que o outro
  // preencheu.
  const avisoAoSair = useAvisoAoSair(false);
  function trocarOperador() {
    const descartar = avisoAoSair.algoNaoSalvo;
    avisoAoSair.sairComAviso(() => {
      if (descartar) reset();
      void openProfileSelector();
    });
  }

  // Confirmação do próprio app (DS, Confirmacao), não a do navegador. Ela vem primeiro; o aviso
  // de entrada não salva envolve a troca de fato, para a liberação da navegação valer para o
  // navigate da troca (a liberação expira logo, e o diálogo de modo espera a resposta).
  const [confirmandoModo, setConfirmandoModo] = useState(false);
  function aplicarModo(next: AppMode) {
    setAppMode(next);
    onChangeMode(next);
    navigate(next === "counter" ? "/balcao" : "/");
  }

  return (
    <CounterSessionContext.Provider value={{ reset, resetKey }}>
      <EscopoAvisoAoSair aviso={avisoAoSair}>
      {avisoAoSair.dialogo}
      <ConfirmDialog
        open={confirmandoModo}
        onOpenChange={setConfirmandoModo}
        title="Abrir o AutoOS completo?"
        description="Todas as telas ficam disponíveis neste computador. Para voltar ao Balcão, use o ícone no pé do menu ou Ctrl+K."
        confirmLabel="Abrir modo completo"
        cancelLabel="Continuar no Balcão"
        onConfirm={() => {
          setConfirmandoModo(false);
          avisoAoSair.sairComAviso(() => aplicarModo("standard"));
        }}
        onCancel={() => aplicarModo("counter")}
      />
      <div className="min-h-screen bg-background text-foreground">
        <header className="sticky top-0 z-30 flex min-h-[72px] flex-wrap items-center gap-3 border-b bg-card px-4 py-3 lg:px-8">
          <button type="button" onClick={() => avisoAoSair.sairComAviso(reset)} aria-label="Início do balcão" className="flex min-h-12 items-center gap-3 rounded-xl pr-2 text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring">
            <span aria-hidden="true" className="inline-flex h-10 w-10 items-center justify-center rounded-[10px] bg-primary text-xs font-extrabold text-primary-foreground">OS</span>
            <span>
              <span className="block text-lg font-bold leading-tight">Balcão</span>
              <span className="block text-xs text-muted-foreground">{dataDeHoje()}</span>
            </span>
          </button>
          <div className="ml-auto flex flex-wrap items-center gap-2">
            <Button variant="outline" className="min-h-12 gap-2 rounded-full pl-2 pr-4 text-base" onClick={trocarOperador}>
              <span aria-hidden="true" className="inline-flex h-8 w-8 items-center justify-center rounded-full bg-secondary text-xs font-bold">{iniciais(status?.active_profile_name)}</span>
              {status?.active_profile_name || "Perfil"}
            </Button>
            <Button variant="outline" className="min-h-12 text-base" onClick={() => setConfirmandoModo(true)}>Modo completo</Button>
            {status?.unlocked && <Button variant="outline" size="icon" className="h-12 w-12" aria-label="Bloquear acesso" onClick={() => void lockSensitiveAccess()}><Lock /></Button>}
          </div>
        </header>
        <main className="mx-auto max-w-[1600px] p-4 lg:p-8">
          <Suspense fallback={<CarregandoSkeleton rotulo="Carregando página"><SkeletonPagina /></CarregandoSkeleton>}>
            <Outlet />
          </Suspense>
        </main>
      </div>
      </EscopoAvisoAoSair>
    </CounterSessionContext.Provider>
  );
}
