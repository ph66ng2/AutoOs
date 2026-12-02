import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { useAvisosDesligados } from "@/hooks/useAvisosDesligados";
import { cn } from "@/lib/utils";

const TIPOS: { tipo: string; rotulo: string; quem?: string }[] = [
  { tipo: "os-nova", rotulo: "Nova OS para mim" },
  { tipo: "vence-amanha", rotulo: "Orçamento que vence amanhã", quem: "quem elabora orçamentos" },
  { tipo: "pronto-parado", rotulo: "Pronto há 7 dias sem retirada" },
  { tipo: "peca-chegou", rotulo: "Peça disponível para OS aguardando peça" },
  { tipo: "estoque-baixo", rotulo: "Estoque baixo", quem: "quem cuida do estoque" },
  { tipo: "venda-aprovada", rotulo: "Venda de consumíveis aprovada", quem: "quem tem ações financeiras" },
  { tipo: "portal", rotulo: "Respostas do Portal do Cliente" },
];

/** Perfil › Notificações: o que entra no sino (do perfil, em qualquer computador). O aviso do Windows é deste computador e fica em Configurações › Geral. */
export function PreferenciasNotificacao({ desligados: iniciais, onSaved }: { desligados: string[]; onSaved: () => Promise<unknown> | void }) {
  const { desligados, alternar, salvando, erro } = useAvisosDesligados(iniciais, onSaved);

  return (
    <div className="max-w-3xl space-y-6">
      <Card>
        <CardHeader>
          <CardTitle className="text-base">O que aparece no sino</CardTitle>
          <CardDescription>Vale para o seu perfil em qualquer computador.</CardDescription>
        </CardHeader>
        <CardContent>
          <ul className="divide-y">
            {TIPOS.map(({ tipo, rotulo, quem }) => (
              <li key={tipo}>
                <label className="flex cursor-pointer items-center justify-between gap-4 py-3">
                  <span>
                    <span className="block text-sm font-medium">{rotulo}</span>
                    {quem && <span className="block text-xs text-muted-foreground">Chega só para {quem}.</span>}
                  </span>
                  {/* Mesmo desenho do interruptor de Serviços e do Portal: liga/desliga independente, salva na hora. */}
                  <button
                    type="button"
                    role="switch"
                    aria-checked={!desligados.includes(tipo)}
                    aria-label={rotulo}
                    disabled={salvando}
                    onClick={() => void alternar(tipo, desligados.includes(tipo))}
                    className="relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors duration-rapida focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50"
                  >
                    <span className={cn("absolute inset-0 rounded-full transition-colors duration-rapida", desligados.includes(tipo) ? "bg-track" : "bg-primary")} aria-hidden="true" />
                    <span
                      aria-hidden="true"
                      className={cn(
                        "relative inline-block h-5 w-5 rounded-full bg-card shadow-sm transition-transform duration-rapida ease-saida",
                        desligados.includes(tipo) ? "translate-x-0.5" : "translate-x-5",
                      )}
                    />
                  </button>
                </label>
              </li>
            ))}
          </ul>
          {erro && <p role="alert" className="mt-3 text-sm text-destructive">{erro}</p>}
        </CardContent>
      </Card>
    </div>
  );
}
