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

function conflitoDeConcorrencia(causa: unknown) {
  return String(causa).includes("Conflito de concorrência") || (causa instanceof Error && causa.message.includes("Conflito de concorrência"));
}

/**
 * Configurações › Integrações: canal do Slack (vale para a empresa) e token do bot. O token
 * fica cifrado na configuração da empresa (vale primeiro, em todos os computadores) ou no cofre
 * deste computador (legado, só enquanto a empresa não tem um). Nenhum token vem no instalador.
 * A tela nunca recebe o token.
 */
export function SuporteSlackCard() {
  const { config, error, salvar, salvarDaEmpresa, promover, recarregar } = useConfigSuporte();
  const [canal, setCanal] = useState("");
  const [token, setToken] = useState("");
  const [salvando, setSalvando] = useState(false);
  const detalhes = config?.detalhes_origem ?? null;
  const podeEmpresa = Boolean(detalhes?.chave_disponivel);
  const tokenDigitado = token.trim();
  const usaTokenDaEmpresa = detalhes?.origem === "empresa";
  // Configuração legada multiempresa pode exigir vínculo antes de informar se há token.
  const precisaToken = config?.token_neste_computador === false;
  const podeSalvar = !salvando && Boolean(canal.trim()) && (!precisaToken || Boolean(tokenDigitado));
  const [canalSalvo, setCanalSalvo] = useState("");
  useEffect(() => {
    if (config?.canal) {
      setCanal(config.canal);
      setCanalSalvo(config.canal);
    }
  }, [config?.canal]);
  // Canal mudado ou token digitado e não salvos: sair da tela ou da aba pergunta antes.
  useAvisoAoSair(canal.trim() !== canalSalvo.trim() || tokenDigitado !== "");

  async function gravar(destino: DestinoToken) {
    setSalvando(true);
    try {
      const paraEmpresa = destino === "empresa";
      await (paraEmpresa ? salvarDaEmpresa : salvar)(canal.trim(), tokenDigitado || null);
      setCanalSalvo(canal.trim());
      setToken("");
      window.dispatchEvent(new Event(EVENTO_CONFIG_SUPORTE));
      toast.success(paraEmpresa
        ? "Suporte configurado para toda a empresa."
        : tokenDigitado ? "Suporte configurado neste computador." : "Canal do suporte salvo.");
    } catch (causa) {
      if (conflitoDeConcorrencia(causa)) await recarregar();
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
      if (conflitoDeConcorrencia(causa)) await recarregar();
      toast.error(mensagemDeErro(causa, "Não foi possível concluir."));
    } finally {
      setSalvando(false);
    }
  }

  return (
    <Card>
      <CardHeader className="flex-row items-center justify-between space-y-0">
        <CardTitle>Suporte (Slack)</CardTitle>
        <span className="text-xs font-semibold text-muted-foreground">
          {!config?.token_neste_computador || !config.canal
            ? "Não configurado neste computador"
            : detalhes?.origem ? `Em uso: ${ROTULO_ORIGEM[detalhes.origem]}`
            : "Configurado"}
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
          />
        )}
        <div className="grid gap-3 sm:grid-cols-2">
          <div className="space-y-1.5">
            <Label htmlFor="suporte-canal">ID do canal</Label>
            <Input id="suporte-canal" value={canal} onChange={(e) => setCanal(e.target.value)} placeholder="C0CE5M6GTRV" className="font-mono" disabled={salvando} />
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="suporte-token">
              Token do bot {precisaToken ? "" : "(guardado; preencha só para trocar)"}
            </Label>
            <Input id="suporte-token" type="password" autoComplete="off" value={token} onChange={(e) => setToken(e.target.value)} placeholder="xoxb-…" disabled={salvando} />
          </div>
        </div>
        <div className="flex flex-wrap items-center justify-end gap-2">
          {salvando && <span role="status" className="text-sm text-muted-foreground">Salvando...</span>}
          {(!podeEmpresa || !usaTokenDaEmpresa || tokenDigitado) && (
            <Button type="button" variant={podeEmpresa ? "outline" : "default"} onClick={() => void gravar("computador")} disabled={!podeSalvar}>
              {tokenDigitado ? "Salvar token neste computador" : "Salvar canal"}
            </Button>
          )}
          {podeEmpresa && (
            <Button type="button" onClick={() => void gravar("empresa")} disabled={!podeSalvar || (!tokenDigitado && !usaTokenDaEmpresa)}>
              Configurar para toda a empresa
            </Button>
          )}
        </div>
      </CardContent>
    </Card>
  );
}
