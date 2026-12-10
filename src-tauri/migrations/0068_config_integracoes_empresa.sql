-- SMTP e token do bot do suporte (Slack) configurados uma vez por empresa.
--
-- Uma linha por empresa. A senha SMTP e o token do Slack chegam aqui JÁ CIFRADOS pelo app
-- (XChaCha20-Poly1305, nonce aleatório por gravação, dado associado amarrando empresa,
-- campo e versão da chave; a senha SMTP também amarra host, porta, TLS e usuário). O banco
-- nunca recebe o segredo em texto puro. Sem a chave no computador, a configuração da empresa
-- fica indisponível ali e o app usa o cofre local, como antes.
--
-- A tabela fica no schema privado (fora da API do Supabase) criado na 0066, com RLS ligado e
-- forçado e sem concessões a PUBLIC/anon/authenticated/service_role. Não entra nas regras de
-- sincronização do PowerSync.
CREATE SCHEMA IF NOT EXISTS autoos_privado;
REVOKE ALL ON SCHEMA autoos_privado FROM PUBLIC;

CREATE TABLE IF NOT EXISTS autoos_privado.config_integracoes_empresa (
    empresa_id integer PRIMARY KEY REFERENCES public.empresas(id) ON DELETE CASCADE,

    smtp_host text,
    smtp_porta integer,
    smtp_usa_tls boolean,
    smtp_usuario text,
    smtp_remetente_nome text,
    smtp_remetente_email text,
    -- nonce (24 bytes) || texto cifrado com etiqueta (16 bytes).
    smtp_senha_cifrada bytea,
    smtp_senha_versao_chave smallint,
    smtp_atualizado_em timestamptz,
    smtp_atualizado_por text,

    slack_token_cifrado bytea,
    slack_token_versao_chave smallint,
    slack_atualizado_em timestamptz,
    slack_atualizado_por text,

    criado_em timestamptz NOT NULL DEFAULT now(),

    CONSTRAINT ck_config_integracoes_smtp_porta
        CHECK (smtp_porta IS NULL OR smtp_porta BETWEEN 1 AND 65535),
    CONSTRAINT ck_config_integracoes_smtp_senha
        CHECK ((smtp_senha_cifrada IS NULL) = (smtp_senha_versao_chave IS NULL)
               AND (smtp_senha_cifrada IS NULL OR octet_length(smtp_senha_cifrada) > 40)),
    CONSTRAINT ck_config_integracoes_slack_token
        CHECK ((slack_token_cifrado IS NULL) = (slack_token_versao_chave IS NULL)
               AND (slack_token_cifrado IS NULL OR octet_length(slack_token_cifrado) > 40)),
    -- SMTP completo ou ausente: nunca uma senha sem servidor.
    CONSTRAINT ck_config_integracoes_smtp_completo
        CHECK (smtp_senha_cifrada IS NULL
               OR (smtp_host IS NOT NULL AND smtp_porta IS NOT NULL AND smtp_usa_tls IS NOT NULL
                   AND smtp_usuario IS NOT NULL AND smtp_remetente_nome IS NOT NULL
                   AND smtp_remetente_email IS NOT NULL))
);

ALTER TABLE autoos_privado.config_integracoes_empresa ENABLE ROW LEVEL SECURITY;
ALTER TABLE autoos_privado.config_integracoes_empresa FORCE ROW LEVEL SECURITY;
REVOKE ALL ON autoos_privado.config_integracoes_empresa FROM PUBLIC;

-- Só o papel que aplica as migrations (o mesmo do app desktop) lê e grava. Os comandos do app
-- escolhem a empresa pela sessão; nenhum valor vindo da tela escolhe a linha.
DROP POLICY IF EXISTS app_desktop_config_integracoes ON autoos_privado.config_integracoes_empresa;
CREATE POLICY app_desktop_config_integracoes ON autoos_privado.config_integracoes_empresa
FOR ALL TO CURRENT_USER USING (true) WITH CHECK (true);

DO $$
DECLARE
    papel text;
BEGIN
    FOR papel IN SELECT rolname FROM pg_roles WHERE rolname IN ('anon', 'authenticated', 'service_role')
    LOOP
        EXECUTE format('REVOKE ALL ON SCHEMA autoos_privado FROM %I', papel);
        EXECUTE format('REVOKE ALL ON autoos_privado.config_integracoes_empresa FROM %I', papel);
    END LOOP;
END;
$$;
