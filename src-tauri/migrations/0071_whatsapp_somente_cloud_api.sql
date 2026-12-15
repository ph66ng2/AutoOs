-- 0071: envio de WhatsApp só pela API oficial da Meta (Cloud API), sempre pela fila central.
--
-- O envio direto do desktop (modo `LOCAL`, provedor `EVOLUTION`) foi removido do código. Esta
-- migration não apaga nada: colunas, valores antigos e o histórico das tentativas ficam como
-- estão. Ela só faz o processador central aceitar linhas legadas e para de oferecer o provedor
-- removido:
--
-- * `modo` deixa de importar. Uma linha antiga com `modo = 'LOCAL'` e `provedor = 'CLOUD_API'`
--   passa a ser atendida pelo processador como se fosse `CENTRAL`; trocar o valor da linha
--   continua possível e não muda nada no envio.
-- * Só `provedor = 'CLOUD_API'` com `cloud_phone_number_id` numérico é devolvido ao processador.
--   Uma linha com o provedor antigo fica sem configuração (a tentativa falha com motivo claro).
-- * Os padrões de novas linhas passam a ser `CENTRAL` / `CLOUD_API`.
--
-- A assinatura de `obter_config_envio_whatsapp` é mantida (mesmas colunas, na mesma ordem) para
-- não exigir DROP FUNCTION nem quebrar uma versão anterior do processador durante a publicação;
-- a terceira coluna antiga volta sempre nula.

ALTER TABLE envio_whatsapp_config_empresa ALTER COLUMN modo SET DEFAULT 'CENTRAL';
ALTER TABLE envio_whatsapp_config_empresa ALTER COLUMN provedor SET DEFAULT 'CLOUD_API';

CREATE OR REPLACE FUNCTION public.obter_config_envio_whatsapp(p_empresa_id INTEGER)
RETURNS TABLE (
    provedor TEXT,
    evolution_api_url TEXT,
    cloud_phone_number_id TEXT,
    cloud_idioma TEXT
)
LANGUAGE sql
STABLE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
    SELECT c.provedor, NULL::TEXT, c.cloud_phone_number_id, c.cloud_idioma
    FROM public.envio_whatsapp_config_empresa c
    WHERE c.empresa_id = p_empresa_id
      AND c.provedor = 'CLOUD_API'
      AND c.cloud_phone_number_id ~ '^[0-9]+$';
$$;

-- CREATE OR REPLACE mantém os privilégios da 0034; reforça o mesmo estado.
REVOKE ALL ON FUNCTION public.obter_config_envio_whatsapp(INTEGER) FROM PUBLIC;
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'service_role') THEN
        EXECUTE 'GRANT EXECUTE ON FUNCTION public.obter_config_envio_whatsapp(INTEGER) TO service_role';
    END IF;
END;
$$;
