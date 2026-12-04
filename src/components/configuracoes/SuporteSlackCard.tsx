import { useEffect, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { useConfigSuporte } from "@/hooks/useSuporte";
import { useAvisoAoSair } from "@/hooks/useAvisoAoSair";
import { EVENTO_CONFIG_SUPORTE } from "@/lib/suporte-ponte";
import { mensagemVisivelAoOperador } from "@/lib/operator-errors";
import { OrigemIntegracao, ROTULO_ORIGEM } from "@/components/configuracoes/OrigemIntegracao";

type DestinoToken = "empresa" | "computador";

function mensagemDeErro(causa: unknown, padrao: string) {
  return mensagemVisivelAoOperador(causa) ?? (typeof causa === "string" ? causa : padrao);
}

/**
 * Configurações › Integrações: canal do Slack (vale para a empresa) e token do bot. O token
 * fica cifrado na configuração da empresa (todos os computadores usam) ou no cofre deste
 * computador; o instalador pode trazer um de reserva. A tela nunca recebe o token.
 */
export function SuporteSlackCard() {
  const { config, error, salvar, salvarDaEmpresa, promover, usarNesteComputador } = useConfigSuporte();
  const [canal, setCanal] = useState("");
  const [token, setToken] = useState("");
  const [salvando, setSalvando] = useState(false);
  const detalhes = config?.detalhes_origem ?? null;
  const podeEmpresa = Boolean(detalhes?.chave_disponivel);
  const [destinoEscolhido, setDestinoEscolhido] = useState<DestinoToken | null>(null);
  const destino: DestinoToken = destinoEscolhido ?? (podeEmpresa ? "empresa" : "computador");
  const [canalSalvo, setCanalSalvo] = useState("");
  useEffect(() => {
    if (config?.canal) {
      setCanal(config.canal);
      setCanalSalvo(config.canal);
    }
  }, [config?.canal]);
  // Canal mudado ou token digitado e não salvos: sair da tela ou da aba pergunta antes.
  useAvisoAoSair(canal.trim() !== canalSalvo.trim() || token.trim() !== "");

  async function gravar() {
    setSalvando(true);
    try {
      const tokenDigitado = token.trim() || null;
      const paraEmpresa = Boolean(tokenDigitado) && destino === "empresa";
      await (paraEmpresa ? salvarDaEmpresa : salvar)(canal.trim(), tokenDigitado);
      setCanalSalvo(canal.trim());
      setToken("");
      window.dispatchEvent(new Event(EVENTO_CONFIG_SUPORTE));
      toast.success(paraEmpresa
        ? "Suporte configurado para toda a empresa."
        : tokenDigitado ? "Suporte configurado neste computador." : "Canal do suporte salvo.");
    } catch (causa) {
      toast.error(mensagemDeErro(causa, "Não foi possível salvar."));
    } finally {
      setSalvando(false);
    }
  }

  async function executar(acao: () => Promise<unknown>, sucesso: string) {
    setSalvando(true);
    try {
      await acao();
      window.dispatchEvent(new Event(EVENTO_CONFIG_SUPORTE));
      toast.success(sucesso);
    } catch (causa) {
      toast.error(mensagemDeErro(causa, "Não foi possível concluir."));
    } finally {
      setSalvando(false);
    }
  }

  // Configuração legada multiempresa pode exigir vínculo antes de informar se há token.
  const precisaToken = config?.token_neste_computador === false;
  return (
    <Card>
      <CardHeader className="flex-row items-center justify-between space-y-0">
        <CardTitle>Suporte (Slack)</CardTitle>
        <span className="text-xs font-semibold text-muted-foreground">
          {!config?.token_neste_computador || !config.canal
            ? "Não configurado neste computador"
            : detalhes?.origem ? `Em uso: ${ROTULO_ORIGEM[detalhes.origem]}`
            : config.token_da_instalacao ? "Configurado pela instalação" : "Configurado neste computador"}
        </span>
      </CardHeader>
      <CardContent className="space-y-3">
        {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
        {detalhes && (
          <OrigemIntegracao
            nome="token do Slack"
            detalhes={detalhes}
            ocupado={salvando}
            onPromover={() => executar(promover, "O token deste computador agora vale para toda a empresa.")}
            onUsarNesteComputador={(usar) => executar(
              () => usarNesteComputador(usar),
              usar ? "Este computador passa a usar o próprio token." : "Este computador volta a seguir a configuração da empresa.",
            )}
          />
        )}
        <div className="grid gap-3 sm:grid-cols-2">
          <div className="space-y-1.5">
            <Label htmlFor="suporte-canal">ID do canal</Label>
            <Input id="suporte-canal" value={canal} onChange={(e) => setCanal(e.target.value)} placeholder="C0CE5M6GTRV" className="font-mono" />
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="suporte-token">
              Token do bot {precisaToken ? "" : config?.token_da_instalacao ? "(veio na instalação; preencha só para usar outro)" : "(guardado; preencha só para trocar)"}
            </Label>
            <Input id="suporte-token" type="password" autoComplete="off" value={token} onChange={(e) => setToken(e.target.value)} placeholder="xoxb-…" />
          </div>
        </div>
        {podeEmpresa && (
          <fieldset className="flex flex-wrap items-center gap-4 text-sm">
            <legend className="sr-only">Onde guardar o token</legend>
            <span className="text-muted-foreground">Guardar o token:</span>
            <label className="flex items-center gap-1.5">
              <input type="radio" name="suporte-destino" checked={destino === "empresa"} onChange={() => setDestinoEscolhido("empresa")} />
              Para toda a empresa
            </label>
            <label className="flex items-center gap-1.5">
              <input type="radio" name="suporte-destino" checked={destino === "computador"} onChange={() => setDestinoEscolhido("computador")} />
              Só neste computador
            </label>
          </fieldset>
        )}
        <div className="flex justify-end">
          <Button type="button" onClick={() => void gravar()} disabled={salvando || !canal.trim() || (precisaToken && !token.trim())}>
            {salvando ? "Salvando..." : "Salvar"}
          </Button>
        </div>
      </CardContent>
    </Card>
  );
}
