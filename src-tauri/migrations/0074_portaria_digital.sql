-- 0074: portaria digital no WhatsApp do suporte (número em coexistência com o app WhatsApp Business).
--
-- Só banco: tabelas, roteamento por assunto, fila de ações do bot e as funções que o webhook
-- (`whatsapp-webhook`, PR 2), o motor (`portaria-whatsapp`, PR 3) e a tela do AutoOS (PR 4) chamam.
-- Nada aqui envia mensagem. A portaria pode operar no mesmo `phone_number_id` do BMIBOT
-- (envio central, 0033–0071), compartilhando o número sem exigir coexistência.
--
-- Regras centrais (ver docs/PORTARIA_DIGITAL.md):
--   * Desligada por padrão: `ativa = false` e `modo_observacao = true`. Assim, as entradas são
--     registradas e classificadas, mas nenhuma ação do bot entra na fila.
--   * Silêncio do bot: eco da equipe (`smb_message_echoes`) põe a sessão em EM_ATENDIMENTO_HUMANO e
--     cancela as ações pendentes; a reserva confere de novo antes de cada envio; eco nas últimas 24 h
--     (depois do último encerramento) faz a próxima conversa nascer já em atendimento humano.
--   * Deduplicação por `wamid` em toda entrada (`portaria_eventos`). Nenhum conteúdo de mensagem é
--     guardado; dos ecos da equipe, só `wamid`, número e horário.
--   * Telefones mascarados nos alertas do sino. O `flow_token` só existe em hash (sha256).
--   * Acesso só por funções SECURITY DEFINER; RLS ligado sem políticas e nenhuma concessão de tabela.
--
-- Idempotente: pode rodar de novo no mesmo banco sem erro e sem apagar dados.

-- A chave primária de clientes(id) não basta para FKs que também carregam empresa_id.
DO $$ BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conrelid = 'public.clientes'::regclass
                   AND conname = 'uq_clientes_id_empresa') THEN
        ALTER TABLE public.clientes ADD CONSTRAINT uq_clientes_id_empresa UNIQUE (id, empresa_id);
    END IF;
END $$;

-- ─── Configuração por empresa ───────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS portaria_config (
    empresa_id INTEGER PRIMARY KEY REFERENCES empresas(id) ON DELETE CASCADE,
    phone_number_id TEXT NOT NULL,
    waba_id TEXT,
    flow_id TEXT,
    ativa BOOLEAN NOT NULL DEFAULT false,
    modo_observacao BOOLEAN NOT NULL DEFAULT true,
    fuso TEXT NOT NULL DEFAULT 'America/Bahia',
    horario JSONB NOT NULL DEFAULT '{"seg_sex": [["08:00", "12:00"], ["13:00", "17:00"]]}',
    feriados DATE[] NOT NULL DEFAULT '{}',
    atraso_primeira_resposta_s INTEGER NOT NULL DEFAULT 20,
    sessao_expira_horas INTEGER NOT NULL DEFAULT 24,
    lembrete_apos_min INTEGER NOT NULL DEFAULT 30,
    retencao_meses INTEGER NOT NULL DEFAULT 12,
    criado_em TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    atualizado_em TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT uq_portaria_config_numero UNIQUE (phone_number_id),
    CONSTRAINT chk_portaria_config_numero CHECK (phone_number_id ~ '^[0-9]{1,40}$'),
    CONSTRAINT chk_portaria_config_waba CHECK (waba_id IS NULL OR waba_id ~ '^[0-9]{1,40}$'),
    CONSTRAINT chk_portaria_config_flow CHECK (flow_id IS NULL OR flow_id ~ '^[0-9]{1,40}$'),
    CONSTRAINT chk_portaria_config_fuso CHECK (char_length(fuso) BETWEEN 1 AND 64),
    CONSTRAINT chk_portaria_config_atraso CHECK (atraso_primeira_resposta_s BETWEEN 0 AND 600),
    CONSTRAINT chk_portaria_config_expira CHECK (sessao_expira_horas BETWEEN 1 AND 168),
    CONSTRAINT chk_portaria_config_lembrete CHECK (lembrete_apos_min BETWEEN 5 AND 1440),
    CONSTRAINT chk_portaria_config_retencao CHECK (retencao_meses BETWEEN 1 AND 60),
    CONSTRAINT chk_portaria_config_feriados CHECK (cardinality(feriados) <= 400)
);
CREATE INDEX IF NOT EXISTS idx_portaria_config_waba ON portaria_config (waba_id) WHERE waba_id IS NOT NULL;

-- ─── Assuntos e responsáveis ────────────────────────────────────────────────
-- `rotulo` vira o título da linha na lista interativa do WhatsApp (máx. 24 caracteres na Meta);
-- `descricao` é a linha de baixo (máx. 72).
CREATE TABLE IF NOT EXISTS portaria_assuntos (
    id SERIAL PRIMARY KEY,
    empresa_id INTEGER NOT NULL REFERENCES empresas(id) ON DELETE CASCADE,
    codigo TEXT NOT NULL,
    rotulo TEXT NOT NULL,
    descricao TEXT,
    responsaveis TEXT[] NOT NULL DEFAULT '{}',
    whatsapp_encaminhamento_nome TEXT,
    whatsapp_encaminhamento_telefone TEXT,
    ordem INTEGER NOT NULL DEFAULT 0,
    ativo BOOLEAN NOT NULL DEFAULT true,
    atualizado_em TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT uq_portaria_assuntos_codigo UNIQUE (empresa_id, codigo),
    CONSTRAINT uq_portaria_assuntos_id_empresa UNIQUE (id, empresa_id),
    CONSTRAINT chk_portaria_assuntos_codigo CHECK (codigo IN (
        'ORCAMENTO', 'INSUMOS', 'COMERCIAL', 'FINANCEIRO', 'TECNICO', 'PROJETOS', 'OUTRO')),
    CONSTRAINT chk_portaria_assuntos_rotulo CHECK (char_length(btrim(rotulo)) BETWEEN 1 AND 24),
    CONSTRAINT chk_portaria_assuntos_descricao CHECK (descricao IS NULL OR char_length(descricao) BETWEEN 1 AND 72),
    CONSTRAINT chk_portaria_assuntos_responsaveis CHECK (cardinality(responsaveis) <= 10),
    CONSTRAINT chk_portaria_assuntos_whatsapp_nome CHECK (
        whatsapp_encaminhamento_nome IS NULL OR char_length(btrim(whatsapp_encaminhamento_nome)) BETWEEN 1 AND 80),
    CONSTRAINT chk_portaria_assuntos_whatsapp_telefone CHECK (
        whatsapp_encaminhamento_telefone IS NULL OR whatsapp_encaminhamento_telefone ~ '^[0-9]{10,15}$')
);

-- ─── Lista de concorrentes (só a equipe vê) ─────────────────────────────────
CREATE TABLE IF NOT EXISTS portaria_concorrentes (
    id SERIAL PRIMARY KEY,
    empresa_id INTEGER NOT NULL REFERENCES empresas(id) ON DELETE CASCADE,
    cnpj TEXT NOT NULL,
    nome TEXT,
    observacao TEXT,
    criado_por_profile_id INTEGER,
    criado_em TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT uq_portaria_concorrentes_cnpj UNIQUE (empresa_id, cnpj),
    CONSTRAINT chk_portaria_concorrentes_cnpj CHECK (cnpj ~ '^[0-9]{14}$'),
    CONSTRAINT chk_portaria_concorrentes_textos CHECK (
        char_length(COALESCE(nome, '')) <= 200 AND char_length(COALESCE(observacao, '')) <= 600),
    CONSTRAINT fk_portaria_concorrentes_perfil
        FOREIGN KEY (criado_por_profile_id, empresa_id) REFERENCES security_profiles (id, empresa_id)
        ON DELETE SET NULL (criado_por_profile_id)
);

-- ─── Quem já passou pela portaria ───────────────────────────────────────────
CREATE TABLE IF NOT EXISTS portaria_contatos (
    id BIGSERIAL PRIMARY KEY,
    empresa_id INTEGER NOT NULL REFERENCES empresas(id) ON DELETE CASCADE,
    telefone_chave TEXT NOT NULL,
    wa_user_id TEXT,
    cliente_id INTEGER,
    cnpj TEXT,
    razao_social TEXT,
    nome_fantasia TEXT,
    situacao_cnpj TEXT,
    nome_contato TEXT,
    whatsapp_contato TEXT,
    marcacoes TEXT[] NOT NULL DEFAULT '{}',
    verificado_em TIMESTAMPTZ,
    criado_em TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    atualizado_em TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT uq_portaria_contatos_telefone UNIQUE (empresa_id, telefone_chave),
    CONSTRAINT uq_portaria_contatos_id_empresa UNIQUE (id, empresa_id),
    CONSTRAINT fk_portaria_contatos_cliente FOREIGN KEY (cliente_id, empresa_id)
        REFERENCES clientes (id, empresa_id) ON DELETE SET NULL (cliente_id),
    CONSTRAINT chk_portaria_contatos_chave CHECK (telefone_chave ~ '^([0-9]{8,20}|u:[A-Za-z0-9._:-]{1,100})$'),
    CONSTRAINT chk_portaria_contatos_cnpj CHECK (cnpj IS NULL OR cnpj ~ '^[0-9]{14}$'),
    CONSTRAINT chk_portaria_contatos_whatsapp CHECK (whatsapp_contato IS NULL OR whatsapp_contato ~ '^[0-9]{8,20}$'),
    CONSTRAINT chk_portaria_contatos_textos CHECK (
        char_length(COALESCE(razao_social, '')) <= 200 AND char_length(COALESCE(nome_fantasia, '')) <= 200
        AND char_length(COALESCE(situacao_cnpj, '')) <= 60 AND char_length(COALESCE(nome_contato, '')) <= 80
        AND char_length(COALESCE(wa_user_id, '')) <= 100 AND cardinality(marcacoes) <= 20)
);

-- ─── Sessões de atendimento ─────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS portaria_sessoes (
    id BIGSERIAL PRIMARY KEY,
    empresa_id INTEGER NOT NULL REFERENCES empresas(id) ON DELETE CASCADE,
    telefone_chave TEXT NOT NULL,
    telefone_wa TEXT,
    wa_user_id TEXT,
    nome_perfil TEXT,
    protocolo TEXT NOT NULL,
    estado TEXT NOT NULL DEFAULT 'NOVA',
    contato_id BIGINT,
    cliente_id INTEGER,
    reconhecido_por TEXT,
    reconhecido_autoos BOOLEAN NOT NULL DEFAULT false,
    nome_tratamento TEXT,
    assunto_codigo TEXT,
    responsaveis TEXT[],
    marcacoes TEXT[] NOT NULL DEFAULT '{}',
    flow_tokens_hash TEXT[] NOT NULL DEFAULT '{}',
    tentativas_cnpj SMALLINT NOT NULL DEFAULT 0,
    reenvios_flow SMALLINT NOT NULL DEFAULT 0,
    tentativas_invalidas SMALLINT NOT NULL DEFAULT 0,
    lembrete_enviado BOOLEAN NOT NULL DEFAULT false,
    aviso_fora_horario_enviado BOOLEAN NOT NULL DEFAULT false,
    fora_do_horario BOOLEAN NOT NULL DEFAULT false,
    situacao_horario TEXT,
    primeira_entrada_em TIMESTAMPTZ NOT NULL,
    ultima_entrada_em TIMESTAMPTZ NOT NULL,
    ultimo_bot_em TIMESTAMPTZ,
    humano_assumiu_em TIMESTAMPTZ,
    ultimo_humano_em TIMESTAMPTZ,
    estado_antes_eco TEXT,
    encaminhada_em TIMESTAMPTZ,
    encerrada_em TIMESTAMPTZ,
    encerrada_por_profile_id INTEGER,
    criado_em TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    atualizado_em TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT uq_portaria_sessoes_protocolo UNIQUE (empresa_id, protocolo),
    CONSTRAINT uq_portaria_sessoes_id_empresa UNIQUE (id, empresa_id),
    CONSTRAINT fk_portaria_sessoes_cliente FOREIGN KEY (cliente_id, empresa_id)
        REFERENCES clientes (id, empresa_id) ON DELETE SET NULL (cliente_id),
    CONSTRAINT chk_portaria_sessoes_estado CHECK (estado IN (
        'NOVA', 'AGUARDANDO_FORMULARIO', 'AGUARDANDO_CONFIRMACAO', 'AGUARDANDO_ASSUNTO',
        'ENCAMINHADA', 'EM_ATENDIMENTO_HUMANO', 'ENCERRADA', 'EXPIRADA')),
    CONSTRAINT chk_portaria_sessoes_protocolo CHECK (protocolo ~ '^PT-[0-9]{6}-[0-9]{3,6}$'),
    CONSTRAINT chk_portaria_sessoes_chave CHECK (telefone_chave ~ '^([0-9]{8,20}|u:[A-Za-z0-9._:-]{1,100})$'),
    CONSTRAINT chk_portaria_sessoes_telefone CHECK (telefone_wa IS NULL OR telefone_wa ~ '^[0-9]{8,20}$'),
    CONSTRAINT chk_portaria_sessoes_reconhecido CHECK (
        reconhecido_por IS NULL OR reconhecido_por IN ('CLIENTE', 'CONTATO_CLIENTE', 'PORTARIA')),
    CONSTRAINT chk_portaria_sessoes_horario CHECK (
        situacao_horario IS NULL OR situacao_horario IN ('DENTRO', 'ALMOCO', 'FORA')),
    CONSTRAINT chk_portaria_sessoes_textos CHECK (
        char_length(COALESCE(nome_perfil, '')) <= 80 AND char_length(COALESCE(nome_tratamento, '')) <= 80
        AND char_length(COALESCE(wa_user_id, '')) <= 100 AND cardinality(marcacoes) <= 20
        AND cardinality(flow_tokens_hash) <= 5),
    CONSTRAINT chk_portaria_sessoes_fechada CHECK (
        (estado IN ('ENCERRADA', 'EXPIRADA')) = (encerrada_em IS NOT NULL)),
    CONSTRAINT fk_portaria_sessoes_contato
        FOREIGN KEY (contato_id, empresa_id) REFERENCES portaria_contatos (id, empresa_id)
        ON DELETE SET NULL (contato_id),
    CONSTRAINT fk_portaria_sessoes_perfil
        FOREIGN KEY (encerrada_por_profile_id, empresa_id) REFERENCES security_profiles (id, empresa_id)
        ON DELETE SET NULL (encerrada_por_profile_id)
);
-- Uma sessão aberta por número e empresa.
CREATE UNIQUE INDEX IF NOT EXISTS uq_portaria_sessoes_aberta
    ON portaria_sessoes (empresa_id, telefone_chave)
    WHERE estado NOT IN ('ENCERRADA', 'EXPIRADA');
CREATE INDEX IF NOT EXISTS idx_portaria_sessoes_fechadas
    ON portaria_sessoes (empresa_id, telefone_chave, encerrada_em DESC)
    WHERE estado IN ('ENCERRADA', 'EXPIRADA');
CREATE INDEX IF NOT EXISTS idx_portaria_sessoes_abertas_atividade
    ON portaria_sessoes (ultima_entrada_em)
    WHERE estado NOT IN ('ENCERRADA', 'EXPIRADA');
CREATE INDEX IF NOT EXISTS idx_portaria_sessoes_lista
    ON portaria_sessoes (empresa_id, ultima_entrada_em DESC);

-- Contador do protocolo PT-AAMMDD-NNN por empresa e dia (no fuso da empresa).
CREATE TABLE IF NOT EXISTS portaria_protocolos (
    empresa_id INTEGER NOT NULL REFERENCES empresas(id) ON DELETE CASCADE,
    dia DATE NOT NULL,
    ultimo INTEGER NOT NULL,
    PRIMARY KEY (empresa_id, dia),
    CONSTRAINT chk_portaria_protocolos_ultimo CHECK (ultimo BETWEEN 1 AND 999999)
);

-- ─── Eventos (deduplicação por wamid; sem conteúdo de mensagem) ─────────────
CREATE TABLE IF NOT EXISTS portaria_eventos (
    wamid TEXT PRIMARY KEY,
    empresa_id INTEGER NOT NULL REFERENCES empresas(id) ON DELETE CASCADE,
    sessao_id BIGINT,
    telefone_chave TEXT NOT NULL,
    origem TEXT NOT NULL,
    tipo TEXT NOT NULL,
    momento TIMESTAMPTZ NOT NULL,
    recebido_em TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT chk_portaria_eventos_wamid CHECK (char_length(wamid) BETWEEN 1 AND 200),
    CONSTRAINT chk_portaria_eventos_origem CHECK (origem IN ('CLIENTE', 'EQUIPE_APP', 'BOT')),
    CONSTRAINT chk_portaria_eventos_tipo CHECK (tipo ~ '^[a-z_]{1,40}$'),
    CONSTRAINT uq_portaria_eventos_wamid_empresa UNIQUE (wamid, empresa_id),
    CONSTRAINT fk_portaria_eventos_sessao
        FOREIGN KEY (sessao_id, empresa_id) REFERENCES portaria_sessoes (id, empresa_id)
        ON DELETE SET NULL (sessao_id)
);
CREATE INDEX IF NOT EXISTS idx_portaria_eventos_numero
    ON portaria_eventos (empresa_id, telefone_chave, origem, momento DESC);
CREATE INDEX IF NOT EXISTS idx_portaria_eventos_sessao ON portaria_eventos (sessao_id) WHERE sessao_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_portaria_eventos_recebido ON portaria_eventos (recebido_em);

-- Entradas recebidas durante o eco provisório de uma ação do bot. O conteúdo fica
-- apenas até a reconciliação, para reprocessar em ordem ou descartar se houve humano real.
CREATE TABLE IF NOT EXISTS portaria_entradas_pendentes_eco (
    wamid TEXT PRIMARY KEY,
    empresa_id INTEGER NOT NULL REFERENCES empresas(id) ON DELETE CASCADE,
    sessao_id BIGINT NOT NULL,
    phone_number_id TEXT NOT NULL,
    de TEXT,
    wa_user_id TEXT,
    tipo TEXT NOT NULL CHECK (tipo IN ('entrada', 'botao', 'flow')),
    argumento JSONB NOT NULL,
    momento TIMESTAMPTZ NOT NULL,
    flow_token_hash TEXT,
    recebido_em TIMESTAMPTZ NOT NULL DEFAULT statement_timestamp(),
    CONSTRAINT fk_portaria_entradas_eco_evento FOREIGN KEY (wamid, empresa_id)
        REFERENCES portaria_eventos (wamid, empresa_id) ON DELETE CASCADE,
    CONSTRAINT fk_portaria_entradas_eco_sessao FOREIGN KEY (sessao_id, empresa_id)
        REFERENCES portaria_sessoes (id, empresa_id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_portaria_entradas_pendentes_eco_sessao
    ON portaria_entradas_pendentes_eco (sessao_id, recebido_em, wamid);

-- ─── Fila de ações do bot ───────────────────────────────────────────────────
-- CONSULTAR_CNPJ não é mensagem: o motor consulta a internet e responde com
-- `portaria_registrar_consulta_cnpj`. Os demais tipos são mensagens para o cliente.
CREATE TABLE IF NOT EXISTS portaria_acoes (
    id BIGSERIAL PRIMARY KEY,
    empresa_id INTEGER NOT NULL REFERENCES empresas(id) ON DELETE CASCADE,
    sessao_id BIGINT NOT NULL,
    tipo TEXT NOT NULL,
    payload JSONB NOT NULL DEFAULT '{}',
    enviar_apos TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    estado TEXT NOT NULL DEFAULT 'PENDENTE',
    wamid TEXT,
    motivo TEXT,
    criada_em TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    reservada_em TIMESTAMPTZ,
    enviada_em TIMESTAMPTZ,
    concluida_em TIMESTAMPTZ,
    CONSTRAINT chk_portaria_acoes_tipo CHECK (tipo IN (
        'SAUDACAO_FLOW', 'LEMBRETE', 'REENVIAR_FLOW', 'CONSULTAR_CNPJ', 'CONFIRMAR_EMPRESA',
        'REPETIR_CONFIRMACAO', 'MENU_ASSUNTO', 'REPETIR_MENU', 'PASSAGEM', 'AVISO_FORA_HORARIO',
        'CARTAO_CONTATO')),
    CONSTRAINT chk_portaria_acoes_estado CHECK (estado IN (
        'PENDENTE', 'ENVIANDO', 'ENVIADA', 'CANCELADA', 'FALHOU', 'INCERTA')),
    CONSTRAINT chk_portaria_acoes_wamid CHECK (wamid IS NULL OR char_length(wamid) BETWEEN 1 AND 200),
    CONSTRAINT chk_portaria_acoes_motivo CHECK (char_length(COALESCE(motivo, '')) <= 300),
    CONSTRAINT chk_portaria_acoes_payload CHECK (jsonb_typeof(payload) = 'object'),
    CONSTRAINT fk_portaria_acoes_sessao
        FOREIGN KEY (sessao_id, empresa_id) REFERENCES portaria_sessoes (id, empresa_id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_portaria_acoes_fila
    ON portaria_acoes (enviar_apos, id) WHERE estado = 'PENDENTE';
CREATE INDEX IF NOT EXISTS idx_portaria_acoes_enviando
    ON portaria_acoes (reservada_em) WHERE estado = 'ENVIANDO';
CREATE INDEX IF NOT EXISTS idx_portaria_acoes_sessao ON portaria_acoes (sessao_id, estado);
CREATE UNIQUE INDEX IF NOT EXISTS uq_portaria_acoes_wamid ON portaria_acoes (wamid) WHERE wamid IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_portaria_acoes_criada ON portaria_acoes (criada_em);
ALTER TABLE public.portaria_acoes
    ADD COLUMN IF NOT EXISTS eco_cancelamento_wamid TEXT;
ALTER TABLE public.portaria_acoes DROP CONSTRAINT IF EXISTS chk_portaria_acoes_tipo;
ALTER TABLE public.portaria_acoes ADD CONSTRAINT chk_portaria_acoes_tipo CHECK (tipo IN (
    'SAUDACAO_FLOW', 'LEMBRETE', 'REENVIAR_FLOW', 'CONSULTAR_CNPJ', 'CONFIRMAR_EMPRESA',
    'REPETIR_CONFIRMACAO', 'MENU_ASSUNTO', 'REPETIR_MENU', 'PASSAGEM', 'AVISO_FORA_HORARIO',
    'CARTAO_CONTATO'));

-- ─── Cache de consulta de CNPJ (dado público da Receita; vale 30 dias) ──────
CREATE TABLE IF NOT EXISTS portaria_cnpj_cache (
    cnpj TEXT PRIMARY KEY,
    razao_social TEXT,
    nome_fantasia TEXT,
    situacao TEXT,
    municipio TEXT,
    uf TEXT,
    fonte TEXT NOT NULL,
    consultado_em TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT chk_portaria_cnpj_cache_cnpj CHECK (cnpj ~ '^[0-9]{14}$'),
    CONSTRAINT chk_portaria_cnpj_cache_fonte CHECK (fonte IN ('BRASILAPI', 'RECEITAWS')),
    CONSTRAINT chk_portaria_cnpj_cache_textos CHECK (
        char_length(COALESCE(razao_social, '')) <= 200 AND char_length(COALESCE(nome_fantasia, '')) <= 200
        AND char_length(COALESCE(situacao, '')) <= 60 AND char_length(COALESCE(municipio, '')) <= 100
        AND (uf IS NULL OR uf ~ '^[A-Z]{2}$'))
);
CREATE INDEX IF NOT EXISTS idx_portaria_cnpj_cache_consultado ON portaria_cnpj_cache (consultado_em);

-- Reconhecimento pelo número: a mesma chave de 0069, indexada por empresa.
CREATE INDEX IF NOT EXISTS idx_clientes_portaria_telefone
    ON clientes (empresa_id, public.autoos_whatsapp_chave_telefone(telefone));
CREATE INDEX IF NOT EXISTS idx_clientes_portaria_telefone2
    ON clientes (empresa_id, public.autoos_whatsapp_chave_telefone(telefone_secundario))
    WHERE telefone_secundario IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_cliente_contatos_portaria_telefone
    ON cliente_contatos (empresa_id, public.autoos_whatsapp_chave_telefone(telefone))
    WHERE telefone IS NOT NULL;

-- ─── Alertas do sino ────────────────────────────────────────────────────────
ALTER TABLE portal_alertas DROP CONSTRAINT IF EXISTS chk_portal_alertas_tipo;
ALTER TABLE portal_alertas ADD CONSTRAINT chk_portal_alertas_tipo CHECK (tipo IN (
    'RESPOSTA_RECEBIDA', 'RESPOSTA_ALTERADA', 'RESPOSTA_CANCELADA',
    'DECISAO_EFETIVADA', 'EFETIVACAO_FALHOU',
    'NEGOCIACAO_SOLICITADA', 'CORRECAO_SOLICITADA', 'DUVIDA_RECEBIDA',
    'CODIGO_NAO_ENTREGUE', 'WHATSAPP_RECEBIDO',
    'PORTARIA_ENCAMINHADA', 'PORTARIA_ABANDONADA', 'PORTARIA_DESCONECTADA'
));

-- ═══ Funções puras ══════════════════════════════════════════════════════════

-- Dígitos verificadores do CNPJ numérico (14 dígitos, não todos iguais).
CREATE OR REPLACE FUNCTION public.portaria_cnpj_valido(p_cnpj TEXT)
RETURNS BOOLEAN
LANGUAGE plpgsql IMMUTABLE
SET search_path = pg_catalog
AS $$
DECLARE
    v TEXT := COALESCE(p_cnpj, '');
    v_pesos1 INTEGER[] := ARRAY[5, 4, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2];
    v_pesos2 INTEGER[] := ARRAY[6, 5, 4, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2];
    v_soma INTEGER;
    v_dv INTEGER;
BEGIN
    IF v !~ '^[0-9]{14}$' OR v ~ '^(.)\1{13}$' THEN
        RETURN FALSE;
    END IF;
    v_soma := 0;
    FOR i IN 1..12 LOOP
        v_soma := v_soma + substr(v, i, 1)::INTEGER * v_pesos1[i];
    END LOOP;
    v_dv := CASE WHEN v_soma % 11 < 2 THEN 0 ELSE 11 - v_soma % 11 END;
    IF v_dv <> substr(v, 13, 1)::INTEGER THEN
        RETURN FALSE;
    END IF;
    v_soma := 0;
    FOR i IN 1..13 LOOP
        v_soma := v_soma + substr(v, i, 1)::INTEGER * v_pesos2[i];
    END LOOP;
    v_dv := CASE WHEN v_soma % 11 < 2 THEN 0 ELSE 11 - v_soma % 11 END;
    RETURN v_dv = substr(v, 14, 1)::INTEGER;
END;
$$;

-- Situação do horário num momento: DENTRO, ALMOCO (entre duas faixas do mesmo dia) ou FORA
-- (antes da primeira faixa, depois da última, dia sem faixa ou feriado). `p_horario` aceita
-- `seg_sex` e chaves por dia (`seg`, `ter`, `qua`, `qui`, `sex`, `sab`, `dom`), que têm prioridade.
-- Cada faixa é ["HH:MM", "HH:MM"], início incluído e fim excluído.
CREATE OR REPLACE FUNCTION public.portaria_situacao_horario(
    p_horario JSONB,
    p_feriados DATE[],
    p_fuso TEXT,
    p_momento TIMESTAMPTZ
)
RETURNS TEXT
LANGUAGE plpgsql STABLE
SET search_path = pg_catalog
AS $$
DECLARE
    v_local TIMESTAMP;
    v_hora TIME;
    v_dow INTEGER;
    v_faixas JSONB;
    v_faixa JSONB;
    v_passou BOOLEAN := FALSE;
    v_falta BOOLEAN := FALSE;
BEGIN
    IF p_momento IS NULL OR p_fuso IS NULL THEN
        RETURN 'FORA';
    END IF;
    v_local := p_momento AT TIME ZONE p_fuso;
    IF v_local::DATE = ANY (COALESCE(p_feriados, '{}'::DATE[])) THEN
        RETURN 'FORA';
    END IF;
    v_hora := v_local::TIME;
    v_dow := EXTRACT(ISODOW FROM v_local)::INTEGER;
    v_faixas := COALESCE(
        p_horario -> (ARRAY['seg', 'ter', 'qua', 'qui', 'sex', 'sab', 'dom'])[v_dow],
        CASE WHEN v_dow <= 5 THEN p_horario -> 'seg_sex' END);
    IF v_faixas IS NULL OR jsonb_typeof(v_faixas) <> 'array' THEN
        RETURN 'FORA';
    END IF;
    FOR v_faixa IN SELECT f FROM jsonb_array_elements(v_faixas) AS e(f) LOOP
        IF v_hora >= (v_faixa ->> 0)::TIME AND v_hora < (v_faixa ->> 1)::TIME THEN
            RETURN 'DENTRO';
        END IF;
        IF v_hora >= (v_faixa ->> 1)::TIME THEN
            v_passou := TRUE;
        END IF;
        IF v_hora < (v_faixa ->> 0)::TIME THEN
            v_falta := TRUE;
        END IF;
    END LOOP;
    RETURN CASE WHEN v_passou AND v_falta THEN 'ALMOCO' ELSE 'FORA' END;
END;
$$;

-- Abertura de hoje: se o momento cai antes da primeira faixa de um dia útil sem feriado,
-- devolve o início dessa faixa (HH24:MI); em qualquer outro caso, NULL.
CREATE OR REPLACE FUNCTION public.portaria_abertura_hoje(
    p_horario JSONB,
    p_feriados DATE[],
    p_fuso TEXT,
    p_momento TIMESTAMPTZ
)
RETURNS TEXT
LANGUAGE plpgsql STABLE
SET search_path = pg_catalog
AS $$
DECLARE
    v_local TIMESTAMP;
    v_hora TIME;
    v_dow INTEGER;
    v_faixas JSONB;
    v_primeira TIME;
BEGIN
    IF p_momento IS NULL OR p_fuso IS NULL THEN
        RETURN NULL;
    END IF;
    v_local := p_momento AT TIME ZONE p_fuso;
    IF v_local::DATE = ANY (COALESCE(p_feriados, '{}'::DATE[])) THEN
        RETURN NULL;
    END IF;
    v_hora := v_local::TIME;
    v_dow := EXTRACT(ISODOW FROM v_local)::INTEGER;
    v_faixas := COALESCE(
        p_horario -> (ARRAY['seg', 'ter', 'qua', 'qui', 'sex', 'sab', 'dom'])[v_dow],
        CASE WHEN v_dow <= 5 THEN p_horario -> 'seg_sex' END);
    IF v_faixas IS NULL OR jsonb_typeof(v_faixas) <> 'array' OR jsonb_array_length(v_faixas) = 0 THEN
        RETURN NULL;
    END IF;
    SELECT min((f ->> 0)::TIME) INTO v_primeira FROM jsonb_array_elements(v_faixas) AS e(f);
    IF v_primeira IS NOT NULL AND v_hora < v_primeira THEN
        RETURN to_char(v_primeira, 'HH24:MI');
    END IF;
    RETURN NULL;
END;
$$;

-- Próxima abertura ainda hoje (antes do expediente ou durante intervalo/almoço):
-- devolve o início da próxima faixa de hoje estritamente posterior ao horário local (HH24:MI), ou NULL.
CREATE OR REPLACE FUNCTION public.portaria_proxima_abertura_hoje(
    p_horario JSONB,
    p_feriados DATE[],
    p_fuso TEXT,
    p_momento TIMESTAMPTZ
)
RETURNS TEXT
LANGUAGE plpgsql STABLE
SET search_path = pg_catalog
AS $$
DECLARE
    v_local TIMESTAMP;
    v_hora TIME;
    v_dow INTEGER;
    v_faixas JSONB;
    v_proxima TIME;
BEGIN
    IF p_momento IS NULL OR p_fuso IS NULL THEN
        RETURN NULL;
    END IF;
    v_local := p_momento AT TIME ZONE p_fuso;
    IF v_local::DATE = ANY (COALESCE(p_feriados, '{}'::DATE[])) THEN
        RETURN NULL;
    END IF;
    v_hora := v_local::TIME;
    v_dow := EXTRACT(ISODOW FROM v_local)::INTEGER;
    v_faixas := COALESCE(
        p_horario -> (ARRAY['seg', 'ter', 'qua', 'qui', 'sex', 'sab', 'dom'])[v_dow],
        CASE WHEN v_dow <= 5 THEN p_horario -> 'seg_sex' END);
    IF v_faixas IS NULL OR jsonb_typeof(v_faixas) <> 'array' OR jsonb_array_length(v_faixas) = 0 THEN
        RETURN NULL;
    END IF;
    SELECT min((f ->> 0)::TIME) INTO v_proxima
    FROM jsonb_array_elements(v_faixas) AS e(f)
    WHERE (f ->> 0)::TIME > v_hora;
    IF v_proxima IS NOT NULL THEN
        RETURN to_char(v_proxima, 'HH24:MI');
    END IF;
    RETURN NULL;
END;
$$;

-- Ação compatível com o estado da sessão (conferido na reserva).
CREATE OR REPLACE FUNCTION public.portaria_acao_vale_no_estado(p_tipo TEXT, p_estado TEXT)
RETURNS BOOLEAN
LANGUAGE sql IMMUTABLE
SET search_path = pg_catalog
AS $$
    SELECT CASE
        WHEN p_tipo IN ('SAUDACAO_FLOW', 'LEMBRETE', 'REENVIAR_FLOW') THEN p_estado = 'AGUARDANDO_FORMULARIO'
        WHEN p_tipo IN ('CONSULTAR_CNPJ', 'CONFIRMAR_EMPRESA', 'REPETIR_CONFIRMACAO') THEN p_estado = 'AGUARDANDO_CONFIRMACAO'
        WHEN p_tipo IN ('MENU_ASSUNTO', 'REPETIR_MENU') THEN p_estado = 'AGUARDANDO_ASSUNTO'
        WHEN p_tipo IN ('PASSAGEM', 'AVISO_FORA_HORARIO', 'CARTAO_CONTATO') THEN p_estado = 'ENCAMINHADA'
        ELSE FALSE
    END
$$;

-- Texto curto vindo de fora: sem caracteres de controle, aparado e limitado.
CREATE OR REPLACE FUNCTION public.portaria_texto(p_valor TEXT, p_max INTEGER)
RETURNS TEXT
LANGUAGE sql IMMUTABLE
SET search_path = pg_catalog
AS $$
    SELECT NULLIF(left(btrim(regexp_replace(COALESCE(p_valor, ''), '[[:cntrl:]]+', ' ', 'g')), p_max), '')
$$;

-- Chave da conversa: telefone (chave de 0069) ou, sem telefone, o identificador de usuário (BSUID).
CREATE OR REPLACE FUNCTION public.portaria_chave(p_de TEXT, p_wa_user_id TEXT)
RETURNS TEXT
LANGUAGE plpgsql IMMUTABLE
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_de TEXT := regexp_replace(COALESCE(p_de, ''), '[^0-9]', '', 'g');
    v_uid TEXT := btrim(COALESCE(p_wa_user_id, ''));
    v_chave TEXT;
BEGIN
    IF char_length(v_de) BETWEEN 8 AND 20 THEN
        v_chave := public.autoos_whatsapp_chave_telefone(v_de);
        IF v_chave ~ '^[0-9]{8,20}$' THEN
            RETURN v_chave;
        END IF;
    END IF;
    IF v_uid ~ '^[A-Za-z0-9._:-]{1,100}$' THEN
        RETURN 'u:' || v_uid;
    END IF;
    RETURN NULL;
END;
$$;

CREATE OR REPLACE FUNCTION public.portaria_formatar_cnpj(p_cnpj TEXT)
RETURNS TEXT
LANGUAGE sql IMMUTABLE
SET search_path = pg_catalog
AS $$
    SELECT CASE WHEN p_cnpj ~ '^[0-9]{14}$'
                THEN substr(p_cnpj, 1, 2) || '.' || substr(p_cnpj, 3, 3) || '.' || substr(p_cnpj, 6, 3)
                     || '/' || substr(p_cnpj, 9, 4) || '-' || substr(p_cnpj, 13, 2)
           END
$$;

-- ═══ Configuração: validação e assuntos iniciais ════════════════════════════

CREATE OR REPLACE FUNCTION public.portaria_validar_config()
RETURNS TRIGGER
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_chave TEXT;
    v_faixas JSONB;
    v_faixa JSONB;
BEGIN
    NEW.phone_number_id := btrim(NEW.phone_number_id);
    NEW.waba_id := NULLIF(btrim(COALESCE(NEW.waba_id, '')), '');
    NEW.flow_id := NULLIF(btrim(COALESCE(NEW.flow_id, '')), '');
    BEGIN
        PERFORM statement_timestamp() AT TIME ZONE NEW.fuso;
    EXCEPTION WHEN OTHERS THEN
        RAISE EXCEPTION 'PORTARIA_FUSO_INVALIDO';
    END;
    IF jsonb_typeof(NEW.horario) <> 'object' THEN
        RAISE EXCEPTION 'PORTARIA_HORARIO_INVALIDO';
    END IF;
    FOR v_chave, v_faixas IN SELECT key, value FROM jsonb_each(NEW.horario) LOOP
        IF v_chave NOT IN ('seg_sex', 'seg', 'ter', 'qua', 'qui', 'sex', 'sab', 'dom')
           OR jsonb_typeof(v_faixas) <> 'array' OR jsonb_array_length(v_faixas) > 6 THEN
            RAISE EXCEPTION 'PORTARIA_HORARIO_INVALIDO';
        END IF;
        FOR v_faixa IN SELECT f FROM jsonb_array_elements(v_faixas) AS e(f) LOOP
            IF jsonb_typeof(v_faixa) <> 'array' OR jsonb_array_length(v_faixa) <> 2
               OR COALESCE(v_faixa ->> 0, '') !~ '^([01][0-9]|2[0-3]):[0-5][0-9]$'
               OR COALESCE(v_faixa ->> 1, '') !~ '^(([01][0-9]|2[0-3]):[0-5][0-9]|24:00)$'
               OR (v_faixa ->> 0)::TIME >= (v_faixa ->> 1)::TIME THEN
                RAISE EXCEPTION 'PORTARIA_HORARIO_INVALIDO';
            END IF;
        END LOOP;
    END LOOP;
    IF TG_OP = 'UPDATE' THEN
        NEW.atualizado_em := statement_timestamp();
    END IF;
    RETURN NEW;
END;
$$;

DROP TRIGGER IF EXISTS trg_portaria_config_validar ON portaria_config;
CREATE TRIGGER trg_portaria_config_validar
    BEFORE INSERT OR UPDATE ON portaria_config
    FOR EACH ROW EXECUTE FUNCTION public.portaria_validar_config();

-- Roteamento inicial (decisão de 16/12/2026). Não sobrescreve o que a empresa já editou.
CREATE OR REPLACE FUNCTION public.portaria_semear_assuntos(p_empresa INTEGER)
RETURNS INTEGER
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_inseridos INTEGER;
    v_eh_bmi BOOLEAN := FALSE;
BEGIN
    SELECT EXISTS (
        SELECT 1 FROM public.empresas e
        WHERE e.id = p_empresa AND upper(COALESCE(e.nome, '')) LIKE '%BMI%'
    ) INTO v_eh_bmi;

    IF v_eh_bmi THEN
        INSERT INTO public.portaria_assuntos (
            empresa_id, codigo, rotulo, descricao, responsaveis,
            whatsapp_encaminhamento_nome, whatsapp_encaminhamento_telefone, ordem
        )
        VALUES
            (p_empresa, 'ORCAMENTO', 'Orçamento', NULL, ARRAY['Aline'], 'Aline BMI', '5571984214556', 1),
            (p_empresa, 'INSUMOS', 'Compra de insumos', NULL, ARRAY['Aline'], 'Aline BMI', '5571984214556', 2),
            (p_empresa, 'COMERCIAL', 'Comercial e vendas', NULL, ARRAY['Aline'], 'Aline BMI', '5571984214556', 3),
            (p_empresa, 'FINANCEIRO', 'Financeiro', NULL, ARRAY['Aline'], 'Aline BMI', '5571984214556', 4),
            (p_empresa, 'TECNICO', 'Suporte técnico', NULL, ARRAY['Ivan', 'Isaías'], 'Suporte BMI', '5571981650801', 5),
            (p_empresa, 'PROJETOS', 'Projetos', 'RFID e coletor de dados', ARRAY['Medeiros'], 'Medeiros', '5571982235050', 6),
            (p_empresa, 'OUTRO', 'Outro assunto', NULL, ARRAY['Aline'], 'Aline BMI', '5571984214556', 7)
        ON CONFLICT (empresa_id, codigo) DO NOTHING;
    ELSE
        INSERT INTO public.portaria_assuntos (
            empresa_id, codigo, rotulo, descricao, responsaveis,
            whatsapp_encaminhamento_nome, whatsapp_encaminhamento_telefone, ordem
        )
        VALUES
            (p_empresa, 'ORCAMENTO', 'Orçamento', NULL, ARRAY['Comercial'], NULL, NULL, 1),
            (p_empresa, 'INSUMOS', 'Compra de insumos', NULL, ARRAY['Comercial'], NULL, NULL, 2),
            (p_empresa, 'COMERCIAL', 'Comercial e vendas', NULL, ARRAY['Comercial'], NULL, NULL, 3),
            (p_empresa, 'FINANCEIRO', 'Financeiro', NULL, ARRAY['Financeiro'], NULL, NULL, 4),
            (p_empresa, 'TECNICO', 'Suporte técnico', NULL, ARRAY['Suporte'], NULL, NULL, 5),
            (p_empresa, 'PROJETOS', 'Projetos', 'RFID e coletor de dados', ARRAY['Projetos'], NULL, NULL, 6),
            (p_empresa, 'OUTRO', 'Outro assunto', NULL, ARRAY['Atendimento'], NULL, NULL, 7)
        ON CONFLICT (empresa_id, codigo) DO NOTHING;
    END IF;
    GET DIAGNOSTICS v_inseridos = ROW_COUNT;
    RETURN v_inseridos;
END;
$$;

CREATE OR REPLACE FUNCTION public.portaria_config_semear()
RETURNS TRIGGER
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
BEGIN
    PERFORM public.portaria_semear_assuntos(NEW.empresa_id);
    RETURN NULL;
END;
$$;

DROP TRIGGER IF EXISTS trg_portaria_config_semear ON portaria_config;
CREATE TRIGGER trg_portaria_config_semear
    AFTER INSERT ON portaria_config
    FOR EACH ROW EXECUTE FUNCTION public.portaria_config_semear();

-- ═══ Auxiliares internos (sem EXECUTE para ninguém além do dono) ════════════

CREATE OR REPLACE FUNCTION public.portaria_dentro_do_horario(p_empresa INTEGER, p_momento TIMESTAMPTZ)
RETURNS BOOLEAN
LANGUAGE sql STABLE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
    SELECT COALESCE((
        SELECT public.portaria_situacao_horario(c.horario, c.feriados, c.fuso, p_momento) = 'DENTRO'
        FROM public.portaria_config c WHERE c.empresa_id = p_empresa), FALSE)
$$;

CREATE OR REPLACE FUNCTION public.portaria_novo_protocolo(p_empresa INTEGER, p_fuso TEXT, p_momento TIMESTAMPTZ)
RETURNS TEXT
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_dia DATE := (COALESCE(p_momento, statement_timestamp()) AT TIME ZONE COALESCE(p_fuso, 'America/Bahia'))::DATE;
    v_n INTEGER;
BEGIN
    -- A limpeza pode remover contadores antigos. Reconstituir a partir das sessões
    -- existentes mantém a sequência acima de qualquer protocolo ainda retido.
    INSERT INTO public.portaria_protocolos AS p (empresa_id, dia, ultimo)
    SELECT p_empresa, v_dia, COALESCE(MAX(substring(s.protocolo FROM '[0-9]+$')::INTEGER), 0) + 1
    FROM public.portaria_sessoes s
    WHERE s.empresa_id = p_empresa
      AND s.protocolo LIKE 'PT-' || to_char(v_dia, 'YYMMDD') || '-%'
    ON CONFLICT (empresa_id, dia) DO UPDATE
       SET ultimo = GREATEST(p.ultimo, EXCLUDED.ultimo - 1) + 1
    RETURNING p.ultimo INTO v_n;
    RETURN 'PT-' || to_char(v_dia, 'YYMMDD') || '-' || CASE WHEN v_n < 1000 THEN lpad(v_n::TEXT, 3, '0') ELSE v_n::TEXT END;
END;
$$;

-- Trava a conversa (empresa + número) até o fim da transação: entradas, ecos e respostas do
-- mesmo número nunca se cruzam.
CREATE OR REPLACE FUNCTION public.portaria_travar_conversa(p_empresa INTEGER, p_chave TEXT)
RETURNS VOID
LANGUAGE sql
SET search_path = pg_catalog
AS $$
    SELECT pg_advisory_xact_lock(hashtext('portaria:' || p_empresa || ':' || p_chave))
$$;

-- Versão não bloqueante para os lotes (portaria_reservar_acoes e portaria_expirar_sessoes):
-- eles percorrem conversas em ordens diferentes (enviar_apos/id x id da sessão), então esperar
-- pelo lock poderia gerar deadlock entre dois lotes. Conversa ocupada fica para a próxima
-- rodada (coerente com SKIP LOCKED). RPCs unitárias continuam com portaria_travar_conversa.
CREATE OR REPLACE FUNCTION public.portaria_tentar_travar_conversa(p_empresa INTEGER, p_chave TEXT)
RETURNS BOOLEAN
LANGUAGE sql
SET search_path = pg_catalog
AS $$
    SELECT pg_try_advisory_xact_lock(hashtext('portaria:' || p_empresa || ':' || p_chave))
$$;

CREATE OR REPLACE FUNCTION public.portaria_cancelar_pendentes(p_sessao BIGINT, p_motivo TEXT, p_tipos TEXT[] DEFAULT NULL)
RETURNS INTEGER
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_n INTEGER;
BEGIN
    UPDATE public.portaria_acoes
    SET estado = 'CANCELADA', motivo = left(p_motivo, 300), concluida_em = statement_timestamp()
    WHERE sessao_id = p_sessao AND estado = 'PENDENTE'
      AND (p_tipos IS NULL OR tipo = ANY (p_tipos));
    GET DIAGNOSTICS v_n = ROW_COUNT;
    RETURN v_n;
END;
$$;

-- Enfileira uma ação só se o bot pode falar (portaria ativa e fora do modo observação).
CREATE OR REPLACE FUNCTION public.portaria_enfileirar(p_sessao BIGINT, p_tipo TEXT, p_payload JSONB, p_apos TIMESTAMPTZ DEFAULT NULL)
RETURNS BIGINT
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_id BIGINT;
BEGIN
    INSERT INTO public.portaria_acoes (empresa_id, sessao_id, tipo, payload, enviar_apos)
    SELECT s.empresa_id, s.id, p_tipo, COALESCE(p_payload, '{}'::JSONB), COALESCE(p_apos, statement_timestamp())
    FROM public.portaria_sessoes s
    JOIN public.portaria_config c ON c.empresa_id = s.empresa_id
    WHERE s.id = p_sessao AND c.ativa AND NOT c.modo_observacao
    RETURNING id INTO v_id;
    RETURN v_id;
END;
$$;

-- Há ação do bot em andamento (fora o lembrete agendado)? Enquanto houver, mensagens do cliente
-- só são registradas.
CREATE OR REPLACE FUNCTION public.portaria_bot_ocupado(p_sessao BIGINT)
RETURNS BOOLEAN
LANGUAGE sql STABLE
SET search_path = pg_catalog, public
AS $$
    SELECT EXISTS (
        SELECT 1 FROM public.portaria_acoes a
        WHERE a.sessao_id = p_sessao AND a.estado IN ('PENDENTE', 'ENVIANDO') AND a.tipo <> 'LEMBRETE')
$$;

-- Reconhecimento pelo número, sempre na mesma empresa: cadastro do cliente (telefone e telefone
-- secundário), contato ativo do cliente e, por fim, quem já preencheu a portaria.
CREATE OR REPLACE FUNCTION public.portaria_reconhecer(p_empresa INTEGER, p_chave TEXT)
RETURNS TABLE (reconhecido_por TEXT, cliente_id INTEGER, nome TEXT, clientes_distintos INTEGER, contato_id BIGINT)
LANGUAGE plpgsql STABLE
SET search_path = pg_catalog, public
AS $$
#variable_conflict use_column
DECLARE
    v_clientes INTEGER[];
    v_direto BOOLEAN;
    v_por TEXT;
    v_nome TEXT;
    v_cliente INTEGER;
    v_contato BIGINT;
BEGIN
    IF p_chave IS NULL THEN
        RETURN QUERY SELECT NULL::TEXT, NULL::INTEGER, NULL::TEXT, 0, NULL::BIGINT;
        RETURN;
    END IF;

    IF p_chave ~ '^[0-9]{8,20}$' THEN
    v_direto := EXISTS (
        SELECT 1 FROM public.clientes c
        WHERE c.empresa_id = p_empresa AND COALESCE(c.ativo, TRUE)
          AND (public.autoos_whatsapp_chave_telefone(c.telefone) = p_chave
               OR public.autoos_whatsapp_chave_telefone(c.telefone_secundario) = p_chave));
    SELECT array_agg(DISTINCT x.id ORDER BY x.id) INTO v_clientes
    FROM (
        SELECT c.id FROM public.clientes c
        WHERE c.empresa_id = p_empresa AND COALESCE(c.ativo, TRUE)
          AND (public.autoos_whatsapp_chave_telefone(c.telefone) = p_chave
               OR public.autoos_whatsapp_chave_telefone(c.telefone_secundario) = p_chave)
        UNION
        SELECT cc.cliente_id FROM public.cliente_contatos cc
        JOIN public.clientes c ON c.id = cc.cliente_id AND c.empresa_id = cc.empresa_id AND COALESCE(c.ativo, TRUE)
        WHERE cc.empresa_id = p_empresa AND cc.ativo
          AND public.autoos_whatsapp_chave_telefone(cc.telefone) = p_chave
    ) x;

    IF v_clientes IS NOT NULL THEN
        v_por := CASE WHEN v_direto THEN 'CLIENTE' ELSE 'CONTATO_CLIENTE' END;
        v_cliente := v_clientes[1];
        -- O nome da pessoa (contato) é melhor para o tratamento; senão, o nome do cliente.
        SELECT public.portaria_texto(cc.nome, 80) INTO v_nome
        FROM public.cliente_contatos cc
        WHERE cc.empresa_id = p_empresa AND cc.ativo AND cc.cliente_id = v_cliente
          AND public.autoos_whatsapp_chave_telefone(cc.telefone) = p_chave
        ORDER BY cc.id LIMIT 1;
        IF v_nome IS NULL THEN
            SELECT public.portaria_texto(COALESCE(NULLIF(btrim(c.nome_fantasia), ''), NULLIF(btrim(c.nome), ''), c.razao_social), 80)
            INTO v_nome FROM public.clientes c WHERE c.id = v_cliente;
        END IF;
    END IF;
    END IF;

    IF p_chave ~ '^[0-9]{8,20}$' OR p_chave ~ '^u:[A-Za-z0-9._:-]{1,180}$' THEN
        SELECT pc.id INTO v_contato FROM public.portaria_contatos pc
        WHERE pc.empresa_id = p_empresa AND pc.telefone_chave = p_chave;
    END IF;

    -- Quem já preencheu a portaria antes também pula o formulário.
    IF v_por IS NULL AND v_contato IS NOT NULL THEN
        SELECT 'PORTARIA', pc.cliente_id, pc.nome_contato INTO v_por, v_cliente, v_nome
        FROM public.portaria_contatos pc
        WHERE pc.id = v_contato AND pc.nome_contato IS NOT NULL;
    END IF;

    RETURN QUERY SELECT v_por,
                        CASE WHEN v_por = 'PORTARIA' OR cardinality(v_clientes) = 1 THEN v_cliente END,
                        v_nome,
                        COALESCE(cardinality(v_clientes), 0),
                        v_contato;
END;
$$;

-- Sessão aberta do número, travada. Uma sessão parada além de `sessao_expira_horas` expira aqui
-- mesmo (sem esperar a varredura), então a conversa seguinte começa do zero.
CREATE OR REPLACE FUNCTION public.portaria_sessao_aberta(p_empresa INTEGER, p_chave TEXT)
RETURNS BIGINT
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_s public.portaria_sessoes%ROWTYPE;
    v_horas INTEGER;
BEGIN
    SELECT * INTO v_s FROM public.portaria_sessoes s
    WHERE s.empresa_id = p_empresa AND s.telefone_chave = p_chave
      AND s.estado NOT IN ('ENCERRADA', 'EXPIRADA')
    FOR UPDATE;
    IF NOT FOUND THEN
        RETURN NULL;
    END IF;
    SELECT c.sessao_expira_horas INTO v_horas FROM public.portaria_config c WHERE c.empresa_id = p_empresa;
    IF GREATEST(v_s.ultima_entrada_em, COALESCE(v_s.ultimo_humano_em, v_s.ultima_entrada_em))
       < statement_timestamp() - make_interval(hours => COALESCE(v_horas, 24)) THEN
        PERFORM public.portaria_expirar_sessao(v_s.id);
        RETURN NULL;
    END IF;
    RETURN v_s.id;
END;
$$;

-- Resumo para o alerta do sino. Telefones sempre mascarados.
CREATE OR REPLACE FUNCTION public.portaria_detalhe_alerta(p_sessao BIGINT)
RETURNS TEXT
LANGUAGE plpgsql STABLE
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_s public.portaria_sessoes%ROWTYPE;
    v_ct public.portaria_contatos%ROWTYPE;
    v_empresa TEXT;
    v_contato TEXT;
BEGIN
    SELECT * INTO v_s FROM public.portaria_sessoes WHERE id = p_sessao;
    IF v_s.contato_id IS NOT NULL THEN
        SELECT * INTO v_ct FROM public.portaria_contatos WHERE id = v_s.contato_id;
    END IF;
    v_empresa := COALESCE(NULLIF(btrim(v_ct.razao_social), ''), NULLIF(btrim(v_ct.nome_fantasia), ''));
    IF v_empresa IS NULL AND v_s.cliente_id IS NOT NULL THEN
        SELECT COALESCE(NULLIF(btrim(c.razao_social), ''), NULLIF(btrim(c.nome_fantasia), ''), NULLIF(btrim(c.nome), ''))
        INTO v_empresa FROM public.clientes c WHERE c.id = v_s.cliente_id AND c.empresa_id = v_s.empresa_id;
    END IF;
    v_contato := COALESCE(v_ct.nome_contato, v_s.nome_tratamento, v_s.nome_perfil);
    RETURN left(
        'Empresa: ' || COALESCE(public.portaria_texto(v_empresa, 120), 'não informada')
        || ' · CNPJ: ' || COALESCE(public.portaria_formatar_cnpj(v_ct.cnpj), 'não informado')
        || ' · Contato: ' || COALESCE(public.portaria_texto(v_contato, 80), 'não informado')
        || CASE WHEN v_ct.whatsapp_contato IS NOT NULL
                THEN ' · WhatsApp do contato: ' || public.autoos_whatsapp_mascarar(v_ct.whatsapp_contato) ELSE '' END
        || ' · Número: ' || CASE WHEN v_s.telefone_wa IS NOT NULL OR v_s.telefone_chave ~ '^[0-9]+$'
                                 THEN public.autoos_whatsapp_mascarar(COALESCE(v_s.telefone_wa, v_s.telefone_chave))
                                 ELSE 'sem telefone' END
        || ' · Reconhecido no AutoOS: ' || CASE WHEN v_s.reconhecido_autoos THEN 'sim' ELSE 'não' END
        || ' · Horário: ' || CASE v_s.situacao_horario WHEN 'DENTRO' THEN 'dentro do expediente'
                                                       WHEN 'ALMOCO' THEN 'intervalo do almoço'
                                                       WHEN 'FORA' THEN 'fora do expediente'
                                                       ELSE 'não calculado' END
        || CASE WHEN cardinality(v_s.marcacoes) > 0
                THEN ' · Marcações: ' || array_to_string(v_s.marcacoes, ', ') ELSE '' END,
        600);
END;
$$;

-- Expira uma sessão (adquire o advisory da conversa antes de travar a sessão). Formulário nunca preenchido gera, uma vez, a
-- marcação FORMULARIO_ABANDONADO e o alerta para a equipe atender manualmente.
CREATE OR REPLACE FUNCTION public.portaria_expirar_sessao(p_sessao BIGINT)
RETURNS VOID
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_empresa INTEGER;
    v_chave TEXT;
BEGIN
    SELECT empresa_id, telefone_chave INTO v_empresa, v_chave
    FROM public.portaria_sessoes WHERE id = p_sessao;
    IF NOT FOUND THEN RETURN; END IF;
    -- Também para chamadas diretas: advisory da conversa antes de travar/atualizar a sessão.
    PERFORM public.portaria_travar_conversa(v_empresa, v_chave);
    PERFORM public.portaria_marcar_abandono(p_sessao);
    UPDATE public.portaria_sessoes
    SET estado = 'EXPIRADA', encerrada_em = statement_timestamp(), atualizado_em = statement_timestamp()
    WHERE id = p_sessao AND estado NOT IN ('ENCERRADA', 'EXPIRADA');
    DELETE FROM public.portaria_entradas_pendentes_eco WHERE sessao_id = p_sessao;
    PERFORM public.portaria_cancelar_pendentes(p_sessao, 'SESSAO_EXPIRADA');
END;
$$;

CREATE OR REPLACE FUNCTION public.portaria_marcar_abandono(p_sessao BIGINT)
RETURNS BOOLEAN
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_s public.portaria_sessoes%ROWTYPE;
BEGIN
    UPDATE public.portaria_sessoes
    SET marcacoes = array_append(marcacoes, 'FORMULARIO_ABANDONADO'), atualizado_em = statement_timestamp()
    WHERE id = p_sessao AND estado = 'AGUARDANDO_FORMULARIO'
      AND NOT ('FORMULARIO_ABANDONADO' = ANY (marcacoes))
    RETURNING * INTO v_s;
    IF NOT FOUND THEN
        RETURN FALSE;
    END IF;
    INSERT INTO public.portal_alertas (empresa_id, equipamento_id, tipo, titulo, detalhe)
    VALUES (v_s.empresa_id, NULL, 'PORTARIA_ABANDONADA',
            left('Portaria: formulário não preenchido · ' || v_s.protocolo, 200),
            public.portaria_detalhe_alerta(v_s.id));
    RETURN TRUE;
END;
$$;

-- Passagem para a equipe: grava assunto e responsáveis, calcula o horário, enfileira a mensagem
-- de passagem e cria o alerta do sino. Assunto inativo ou ausente vai para OUTRO (triagem).
CREATE OR REPLACE FUNCTION public.portaria_encaminhar(p_sessao BIGINT, p_codigo TEXT, p_momento TIMESTAMPTZ, p_marcacao TEXT DEFAULT NULL)
RETURNS TEXT
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_s public.portaria_sessoes%ROWTYPE;
    v_cfg public.portaria_config%ROWTYPE;
    v_assunto public.portaria_assuntos%ROWTYPE;
    v_situacao TEXT;
    v_nome TEXT;
    v_empresa_nome TEXT;
BEGIN
    SELECT * INTO v_s FROM public.portaria_sessoes WHERE id = p_sessao;
    SELECT * INTO v_cfg FROM public.portaria_config WHERE empresa_id = v_s.empresa_id;
    SELECT * INTO v_assunto FROM public.portaria_assuntos
    WHERE empresa_id = v_s.empresa_id AND codigo = p_codigo AND ativo;
    IF NOT FOUND THEN
        SELECT * INTO v_assunto FROM public.portaria_assuntos WHERE empresa_id = v_s.empresa_id AND codigo = 'OUTRO';
        IF NOT FOUND THEN
            v_assunto.codigo := 'OUTRO';
            v_assunto.rotulo := 'Outro assunto';
            v_assunto.responsaveis := '{}';
        END IF;
    END IF;
    v_situacao := public.portaria_situacao_horario(v_cfg.horario, v_cfg.feriados, v_cfg.fuso, p_momento);

    UPDATE public.portaria_sessoes
    SET estado = 'ENCAMINHADA', assunto_codigo = v_assunto.codigo, responsaveis = v_assunto.responsaveis,
        situacao_horario = v_situacao, fora_do_horario = (v_situacao <> 'DENTRO'),
        encaminhada_em = statement_timestamp(), tentativas_invalidas = 0,
        marcacoes = CASE WHEN p_marcacao IS NULL OR p_marcacao = ANY (marcacoes) THEN marcacoes
                         ELSE array_append(marcacoes, p_marcacao) END,
        atualizado_em = statement_timestamp()
    WHERE id = p_sessao
    RETURNING * INTO v_s;

    PERFORM public.portaria_cancelar_pendentes(p_sessao, 'ENCAMINHADA');
    SELECT COALESCE(pc.nome_contato, v_s.nome_tratamento, v_s.nome_perfil),
           pc.razao_social
    INTO v_nome, v_empresa_nome
    FROM (SELECT 1) x LEFT JOIN public.portaria_contatos pc ON pc.id = v_s.contato_id;
    PERFORM public.portaria_enfileirar(p_sessao, 'PASSAGEM', jsonb_build_object(
        'protocolo', v_s.protocolo,
        'assunto', v_assunto.codigo,
        'assunto_rotulo', v_assunto.rotulo,
        'responsaveis', to_jsonb(v_assunto.responsaveis),
        'nome_contato', v_nome,
        'empresa_nome', v_empresa_nome,
        'whatsapp_encaminhamento_nome', v_assunto.whatsapp_encaminhamento_nome,
        'whatsapp_encaminhamento_telefone', v_assunto.whatsapp_encaminhamento_telefone,
        'horario', v_situacao));

    INSERT INTO public.portal_alertas (empresa_id, equipamento_id, tipo, titulo, detalhe)
    VALUES (v_s.empresa_id, NULL, 'PORTARIA_ENCAMINHADA',
            left('Portaria: ' || v_assunto.rotulo || ' → '
                 || COALESCE(NULLIF(array_to_string(v_assunto.responsaveis, ', '), ''), 'equipe')
                 || ' · ' || v_s.protocolo, 200),
            public.portaria_detalhe_alerta(p_sessao));
    RETURN 'PASSAGEM';
END;
$$;

-- Dados da mensagem de confirmação (com ou sem empresa localizada).
CREATE OR REPLACE FUNCTION public.portaria_payload_confirmacao(p_sessao BIGINT)
RETURNS JSONB
LANGUAGE sql STABLE
SET search_path = pg_catalog, public
AS $$
    SELECT jsonb_build_object(
        'com_empresa', pc.razao_social IS NOT NULL AND NOT ('CNPJ_NAO_ENCONTRADO' = ANY (s.marcacoes))
                       AND NOT ('CONSULTA_INDISPONIVEL' = ANY (s.marcacoes)),
        'razao_social', pc.razao_social,
        'situacao', pc.situacao_cnpj,
        'cnpj', public.portaria_formatar_cnpj(pc.cnpj),
        'nome_contato', COALESCE(pc.nome_contato, s.nome_tratamento, s.nome_perfil),
        'whatsapp_contato', pc.whatsapp_contato)
    FROM public.portaria_sessoes s
    LEFT JOIN public.portaria_contatos pc ON pc.id = s.contato_id
    WHERE s.id = p_sessao
$$;

-- Primeira resposta do bot numa sessão NOVA: reconhecido → menu de assunto; desconhecido →
-- saudação com o formulário (+ um lembrete agendado). Ambas esperam o atraso configurado.
CREATE OR REPLACE FUNCTION public.portaria_iniciar(p_sessao BIGINT)
RETURNS TEXT
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_s public.portaria_sessoes%ROWTYPE;
    v_cfg public.portaria_config%ROWTYPE;
    v_apos TIMESTAMPTZ;
BEGIN
    SELECT * INTO v_s FROM public.portaria_sessoes WHERE id = p_sessao;
    SELECT * INTO v_cfg FROM public.portaria_config WHERE empresa_id = v_s.empresa_id;
    IF v_s.estado <> 'NOVA' OR NOT v_cfg.ativa OR v_cfg.modo_observacao THEN
        RETURN NULL;
    END IF;
    v_apos := statement_timestamp() + make_interval(secs => v_cfg.atraso_primeira_resposta_s);
    IF v_s.reconhecido_por IS NOT NULL THEN
        UPDATE public.portaria_sessoes SET estado = 'AGUARDANDO_ASSUNTO', tentativas_invalidas = 0,
            atualizado_em = statement_timestamp() WHERE id = p_sessao;
        PERFORM public.portaria_enfileirar(p_sessao, 'MENU_ASSUNTO',
            jsonb_build_object('reconhecido', TRUE, 'nome', v_s.nome_tratamento), v_apos);
        RETURN 'MENU_ASSUNTO';
    END IF;
    UPDATE public.portaria_sessoes SET estado = 'AGUARDANDO_FORMULARIO', tentativas_invalidas = 0,
        atualizado_em = statement_timestamp() WHERE id = p_sessao;
    PERFORM public.portaria_enfileirar(p_sessao, 'SAUDACAO_FLOW', '{}'::JSONB, v_apos);
    PERFORM public.portaria_enfileirar(p_sessao, 'LEMBRETE', jsonb_build_object('origem', 'AGENDADO'),
        v_apos + make_interval(mins => v_cfg.lembrete_apos_min));
    RETURN 'SAUDACAO_FLOW';
END;
$$;

-- Mensagem do cliente que não é resposta esperada (texto, áudio, botão fora de contexto),
-- numa sessão aberta e já travada. Devolve (resultado, ação enfileirada).
CREATE OR REPLACE FUNCTION public.portaria_tratar_mensagem(p_sessao BIGINT, p_momento TIMESTAMPTZ)
RETURNS TABLE (resultado TEXT, acao TEXT)
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
#variable_conflict use_column
DECLARE
    v_s public.portaria_sessoes%ROWTYPE;
    v_cfg public.portaria_config%ROWTYPE;
    v_situacao TEXT;
BEGIN
    SELECT * INTO v_s FROM public.portaria_sessoes WHERE id = p_sessao;
    SELECT * INTO v_cfg FROM public.portaria_config WHERE empresa_id = v_s.empresa_id;

    IF v_s.estado = 'EM_ATENDIMENTO_HUMANO' THEN
        RETURN QUERY SELECT 'HUMANO'::TEXT, NULL::TEXT;
        RETURN;
    END IF;
    IF NOT v_cfg.ativa OR v_cfg.modo_observacao THEN
        RETURN QUERY SELECT 'OBSERVACAO'::TEXT, NULL::TEXT;
        RETURN;
    END IF;

    IF v_s.estado = 'ENCAMINHADA' THEN
        -- Um único aviso de fora do expediente por sessão (a passagem fora do horário já o leva).
        v_situacao := public.portaria_situacao_horario(v_cfg.horario, v_cfg.feriados, v_cfg.fuso, p_momento);
        IF v_situacao <> 'DENTRO' AND NOT v_s.fora_do_horario AND NOT v_s.aviso_fora_horario_enviado THEN
            UPDATE public.portaria_sessoes SET aviso_fora_horario_enviado = TRUE, atualizado_em = statement_timestamp()
            WHERE id = p_sessao;
            PERFORM public.portaria_enfileirar(p_sessao, 'AVISO_FORA_HORARIO',
                jsonb_build_object('horario', v_situacao, 'protocolo', v_s.protocolo));
            RETURN QUERY SELECT 'REGISTRADA'::TEXT, 'AVISO_FORA_HORARIO'::TEXT;
            RETURN;
        END IF;
        RETURN QUERY SELECT 'REGISTRADA'::TEXT, NULL::TEXT;
        RETURN;
    END IF;

    IF public.portaria_bot_ocupado(p_sessao) THEN
        RETURN QUERY SELECT 'REGISTRADA'::TEXT, NULL::TEXT;
        RETURN;
    END IF;

    IF v_s.estado = 'NOVA' THEN
        RETURN QUERY SELECT 'NOVA_SESSAO'::TEXT, public.portaria_iniciar(p_sessao);
        RETURN;
    END IF;

    IF v_s.estado = 'AGUARDANDO_FORMULARIO' THEN
        IF v_s.lembrete_enviado THEN
            RETURN QUERY SELECT 'REGISTRADA'::TEXT, NULL::TEXT;
            RETURN;
        END IF;
        PERFORM public.portaria_cancelar_pendentes(p_sessao, 'LEMBRETE_ANTECIPADO', ARRAY['LEMBRETE']);
        UPDATE public.portaria_sessoes SET lembrete_enviado = TRUE, atualizado_em = statement_timestamp()
        WHERE id = p_sessao;
        PERFORM public.portaria_enfileirar(p_sessao, 'LEMBRETE', jsonb_build_object('origem', 'TEXTO'));
        RETURN QUERY SELECT 'REGISTRADA'::TEXT, 'LEMBRETE'::TEXT;
        RETURN;
    END IF;

    IF v_s.estado = 'AGUARDANDO_CONFIRMACAO' THEN
        IF v_s.tentativas_invalidas = 0 THEN
            UPDATE public.portaria_sessoes SET tentativas_invalidas = 1, atualizado_em = statement_timestamp()
            WHERE id = p_sessao;
            PERFORM public.portaria_enfileirar(p_sessao, 'REPETIR_CONFIRMACAO', public.portaria_payload_confirmacao(p_sessao));
            RETURN QUERY SELECT 'REGISTRADA'::TEXT, 'REPETIR_CONFIRMACAO'::TEXT;
            RETURN;
        END IF;
        RETURN QUERY SELECT 'ENCAMINHADA'::TEXT, public.portaria_encaminhar(p_sessao, 'OUTRO', p_momento, 'ASSUNTO_NAO_ESCOLHIDO');
        RETURN;
    END IF;

    IF v_s.estado = 'AGUARDANDO_ASSUNTO' THEN
        IF v_s.tentativas_invalidas = 0 THEN
            UPDATE public.portaria_sessoes SET tentativas_invalidas = 1, atualizado_em = statement_timestamp()
            WHERE id = p_sessao;
            PERFORM public.portaria_enfileirar(p_sessao, 'REPETIR_MENU', '{}'::JSONB);
            RETURN QUERY SELECT 'REGISTRADA'::TEXT, 'REPETIR_MENU'::TEXT;
            RETURN;
        END IF;
        RETURN QUERY SELECT 'ENCAMINHADA'::TEXT, public.portaria_encaminhar(p_sessao, 'OUTRO', p_momento, 'ASSUNTO_NAO_ESCOLHIDO');
        RETURN;
    END IF;

    RETURN QUERY SELECT 'REGISTRADA'::TEXT, NULL::TEXT;
END;
$$;

-- Aplica o resultado da consulta de CNPJ à sessão (já travada) e enfileira a confirmação.
-- p_resultado: ENCONTRADO, NAO_ENCONTRADO ou INDISPONIVEL.
CREATE OR REPLACE FUNCTION public.portaria_aplicar_consulta(
    p_sessao BIGINT,
    p_resultado TEXT,
    p_razao_social TEXT,
    p_nome_fantasia TEXT,
    p_situacao TEXT
)
RETURNS TEXT
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_s public.portaria_sessoes%ROWTYPE;
    v_marca TEXT;
    v_situacao TEXT := upper(public.portaria_texto(p_situacao, 60));
BEGIN
    SELECT * INTO v_s FROM public.portaria_sessoes WHERE id = p_sessao;
    v_marca := CASE
        WHEN p_resultado = 'NAO_ENCONTRADO' THEN 'CNPJ_NAO_ENCONTRADO'
        WHEN p_resultado = 'INDISPONIVEL' THEN 'CONSULTA_INDISPONIVEL'
        WHEN p_resultado = 'ENCONTRADO' AND COALESCE(v_situacao, '') <> 'ATIVA' THEN 'CNPJ_INATIVO'
    END;

    IF p_resultado = 'ENCONTRADO' AND v_s.contato_id IS NOT NULL THEN
        UPDATE public.portaria_contatos
        SET razao_social = public.portaria_texto(p_razao_social, 200),
            nome_fantasia = public.portaria_texto(p_nome_fantasia, 200),
            situacao_cnpj = v_situacao,
            verificado_em = statement_timestamp(),
            marcacoes = CASE WHEN v_marca IS NULL OR v_marca = ANY (marcacoes) THEN marcacoes ELSE array_append(marcacoes, v_marca) END,
            atualizado_em = statement_timestamp()
        WHERE id = v_s.contato_id;
    ELSIF v_marca IS NOT NULL AND v_s.contato_id IS NOT NULL THEN
        UPDATE public.portaria_contatos
        SET marcacoes = CASE WHEN v_marca = ANY (marcacoes) THEN marcacoes ELSE array_append(marcacoes, v_marca) END,
            atualizado_em = statement_timestamp()
        WHERE id = v_s.contato_id;
    END IF;

    UPDATE public.portaria_sessoes
    SET marcacoes = CASE WHEN v_marca IS NULL OR v_marca = ANY (marcacoes) THEN marcacoes ELSE array_append(marcacoes, v_marca) END,
        atualizado_em = statement_timestamp()
    WHERE id = p_sessao;

    IF v_s.estado <> 'AGUARDANDO_CONFIRMACAO' THEN
        RETURN 'IGNORADA';
    END IF;
    PERFORM public.portaria_cancelar_pendentes(p_sessao, 'CONSULTA_CONCLUIDA', ARRAY['CONSULTAR_CNPJ', 'CONFIRMAR_EMPRESA']);
    PERFORM public.portaria_enfileirar(p_sessao, 'CONFIRMAR_EMPRESA', public.portaria_payload_confirmacao(p_sessao));
    RETURN 'CONFIRMAR_EMPRESA';
END;
$$;

-- ═══ RPCs do webhook (service_role) ═════════════════════════════════════════

-- Empresa da portaria neste número, ou NULL (o webhook segue com o BMIBOT / ignora).
CREATE OR REPLACE FUNCTION public.portaria_empresa_do_numero(p_phone_number_id TEXT)
RETURNS INTEGER
LANGUAGE sql STABLE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
    SELECT c.empresa_id FROM public.portaria_config c
    WHERE c.phone_number_id = btrim(COALESCE(p_phone_number_id, ''))
$$;

-- Indica se o wamid citado pertence a um aviso de OS enviado pelo BMIBOT (envio central)
-- neste mesmo phone_number_id. Permite coexistência lógica no mesmo número.
CREATE OR REPLACE FUNCTION public.portaria_wamid_do_envio_central(p_phone_number_id TEXT, p_wamid TEXT)
RETURNS BOOLEAN
LANGUAGE sql STABLE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
    SELECT CASE
        WHEN NULLIF(btrim(COALESCE(p_phone_number_id, '')), '') IS NULL
          OR NULLIF(btrim(COALESCE(p_wamid, '')), '') IS NULL THEN FALSE
        ELSE EXISTS (
            SELECT 1
            FROM public.envios_whatsapp_tentativas t
            WHERE t.mensagem_externa_id = btrim(p_wamid)
              AND t.provedor_usado = 'CLOUD_API'
              AND t.empresa_id = ANY (public.autoos_whatsapp_empresas_do_numero(btrim(p_phone_number_id)))
        )
    END
$$;

-- Mensagem do cliente (texto, mídia, qualquer coisa que não seja resposta do Flow ou botão).
-- resultado: NUMERO_DESCONHECIDO, INVALIDA, DUPLICADO, HUMANO (equipe atende; bot calado),
--            OBSERVACAO (registrada e classificada, nada na fila), NOVA_SESSAO, REGISTRADA, ENCAMINHADA.
-- acao: a ação enfileirada agora, ou NULL.
CREATE OR REPLACE FUNCTION public.portaria_registrar_entrada(
    p_phone_number_id TEXT,
    p_wamid TEXT,
    p_de TEXT,
    p_wa_user_id TEXT,
    p_nome_perfil TEXT,
    p_tipo TEXT,
    p_momento TIMESTAMPTZ
)
RETURNS TABLE (resultado TEXT, sessao_id BIGINT, acao TEXT)
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
#variable_conflict use_column
DECLARE
    v_cfg public.portaria_config%ROWTYPE;
    v_wamid TEXT := btrim(COALESCE(p_wamid, ''));
    v_de TEXT := regexp_replace(COALESCE(p_de, ''), '[^0-9]', '', 'g');
    v_chave TEXT;
    v_tipo TEXT := lower(btrim(COALESCE(p_tipo, '')));
    v_momento TIMESTAMPTZ := LEAST(COALESCE(p_momento, statement_timestamp()), statement_timestamp());
    v_nome TEXT := public.portaria_texto(p_nome_perfil, 80);
    v_uid TEXT := public.portaria_texto(p_wa_user_id, 100);
    v_inserido TEXT;
    v_sessao BIGINT;
    v_rec RECORD;
    v_fechada TIMESTAMPTZ;
    v_eco TIMESTAMPTZ;
    v_eco_anexado BOOLEAN;
    v_provisoria BOOLEAN;
    v_res RECORD;
BEGIN
    SELECT * INTO v_cfg FROM public.portaria_config c WHERE c.phone_number_id = btrim(COALESCE(p_phone_number_id, ''));
    IF NOT FOUND THEN
        RETURN QUERY SELECT 'NUMERO_DESCONHECIDO'::TEXT, NULL::BIGINT, NULL::TEXT;
        RETURN;
    END IF;
    v_chave := public.portaria_chave(v_de, v_uid);
    IF char_length(v_wamid) NOT BETWEEN 1 AND 200 OR v_chave IS NULL THEN
        RETURN QUERY SELECT 'INVALIDA'::TEXT, NULL::BIGINT, NULL::TEXT;
        RETURN;
    END IF;
    IF v_tipo !~ '^[a-z_]{1,40}$' THEN
        v_tipo := 'desconhecido';
    END IF;
    IF char_length(v_de) NOT BETWEEN 8 AND 20 THEN
        v_de := NULL;
    END IF;

    PERFORM public.portaria_travar_conversa(v_cfg.empresa_id, v_chave);

    INSERT INTO public.portaria_eventos (wamid, empresa_id, telefone_chave, origem, tipo, momento)
    VALUES (v_wamid, v_cfg.empresa_id, v_chave, 'CLIENTE', v_tipo, v_momento)
    ON CONFLICT (wamid) DO NOTHING
    RETURNING wamid INTO v_inserido;
    IF v_inserido IS NULL THEN
        RETURN QUERY SELECT 'DUPLICADO'::TEXT, NULL::BIGINT, NULL::TEXT;
        RETURN;
    END IF;

    v_sessao := public.portaria_sessao_aberta(v_cfg.empresa_id, v_chave);

    IF v_sessao IS NOT NULL THEN
        UPDATE public.portaria_sessoes s
        SET ultima_entrada_em = GREATEST(s.ultima_entrada_em, v_momento),
            telefone_wa = COALESCE(v_de, s.telefone_wa), wa_user_id = COALESCE(v_uid, s.wa_user_id),
            nome_perfil = COALESCE(v_nome, s.nome_perfil), atualizado_em = statement_timestamp()
        WHERE s.id = v_sessao;
        UPDATE public.portaria_eventos e SET sessao_id = v_sessao WHERE e.wamid = v_wamid;
        -- Envio em andamento na própria sessão ou, numa sessão substituta humana só por um eco ainda
        -- não confirmado (estado_antes_eco), em outra sessão da mesma conversa.
        IF EXISTS (SELECT 1 FROM public.portaria_sessoes s WHERE s.id = v_sessao AND s.estado = 'EM_ATENDIMENTO_HUMANO')
           AND EXISTS (SELECT 1 FROM public.portaria_acoes a JOIN public.portaria_sessoes sa ON sa.id = a.sessao_id
                       WHERE a.estado = 'ENVIANDO'
                         AND (a.sessao_id = v_sessao
                              OR (sa.empresa_id = v_cfg.empresa_id AND sa.telefone_chave = v_chave
                                  AND EXISTS (SELECT 1 FROM public.portaria_sessoes s2
                                              WHERE s2.id = v_sessao AND s2.estado_antes_eco IS NOT NULL)))) THEN
            INSERT INTO public.portaria_entradas_pendentes_eco
                (wamid, empresa_id, sessao_id, phone_number_id, de, wa_user_id, tipo, argumento, momento)
            SELECT v_wamid, v_cfg.empresa_id, v_sessao, btrim(p_phone_number_id), v_de, p_wa_user_id,
                    'entrada', jsonb_build_object('nome_perfil', p_nome_perfil, 'tipo', p_tipo), v_momento
            ON CONFLICT (wamid) DO NOTHING;
            RETURN QUERY SELECT 'HUMANO'::TEXT, v_sessao, NULL::TEXT;
            RETURN;
        END IF;
        SELECT * INTO v_res FROM public.portaria_tratar_mensagem(v_sessao, v_momento);
        RETURN QUERY SELECT v_res.resultado, v_sessao, v_res.acao;
        RETURN;
    END IF;

    -- Nova conversa. Eco da equipe para este número nas últimas 24 h, depois do último
    -- encerramento, inclusive eco que chegou antes desta mensagem: a equipe já está conversando.
    SELECT max(s.encerrada_em) INTO v_fechada FROM public.portaria_sessoes s
    WHERE s.empresa_id = v_cfg.empresa_id AND s.telefone_chave = v_chave AND s.estado IN ('ENCERRADA', 'EXPIRADA');
    SELECT max(e.momento), bool_or(e.sessao_id IS NOT NULL) INTO v_eco, v_eco_anexado FROM public.portaria_eventos e
    WHERE e.empresa_id = v_cfg.empresa_id AND e.telefone_chave = v_chave AND e.origem = 'EQUIPE_APP'
      AND e.momento >= v_momento - INTERVAL '24 hours'
      AND (v_fechada IS NULL OR e.momento > v_fechada
           -- Eco que ele mesmo disparou a expiração da sessão anterior (chegou depois do prazo,
           -- antes da varredura): ficou sem sessão e foi recebido no instante do encerramento.
           -- Eco antigo da sessão expirada tem sessao_id e não entra por aqui.
           OR (e.sessao_id IS NULL AND e.recebido_em >= v_fechada));
    -- Sessão humana só por eco sem sessão (talvez o de um envio do próprio bot ainda não concluído):
    -- provisória. O eco passa a pertencer a ela e a mensagem fica guardada, para a conclusão do
    -- envio reclassificar o eco, restaurar a sessão e reprocessar a mensagem. Qualquer eco que já
    -- pertencia a uma sessão é humano de fato e mantém o comportamento anterior.
    v_provisoria := v_eco IS NOT NULL AND NOT COALESCE(v_eco_anexado, FALSE);

    SELECT * INTO v_rec FROM public.portaria_reconhecer(v_cfg.empresa_id, v_chave);

    INSERT INTO public.portaria_sessoes AS s
        (empresa_id, telefone_chave, telefone_wa, wa_user_id, nome_perfil, protocolo, estado,
         contato_id, cliente_id, reconhecido_por, reconhecido_autoos, nome_tratamento, marcacoes,
         primeira_entrada_em, ultima_entrada_em, humano_assumiu_em, ultimo_humano_em, estado_antes_eco)
    VALUES
        (v_cfg.empresa_id, v_chave, v_de, v_uid, v_nome,
         public.portaria_novo_protocolo(v_cfg.empresa_id, v_cfg.fuso, v_momento),
         CASE WHEN v_eco IS NOT NULL THEN 'EM_ATENDIMENTO_HUMANO' ELSE 'NOVA' END,
         v_rec.contato_id, v_rec.cliente_id, v_rec.reconhecido_por,
         COALESCE(v_rec.reconhecido_por IN ('CLIENTE', 'CONTATO_CLIENTE'), FALSE),
         COALESCE(v_rec.nome, v_nome),
         (CASE WHEN v_rec.clientes_distintos > 1 THEN ARRAY['CONFERIR_CADASTRO'] ELSE '{}'::TEXT[] END)
         -- Contato recorrente pula o formulário: reavalia CONCORRENTE pelo CNPJ salvo do contato.
         || CASE WHEN EXISTS (SELECT 1 FROM public.portaria_contatos pc
                              JOIN public.portaria_concorrentes k
                                ON k.empresa_id = pc.empresa_id AND k.cnpj = pc.cnpj
                              WHERE pc.id = v_rec.contato_id AND pc.empresa_id = v_cfg.empresa_id)
                 THEN ARRAY['CONCORRENTE'] ELSE '{}'::TEXT[] END,
         v_momento, v_momento, v_eco, v_eco, CASE WHEN v_provisoria THEN 'NOVA' END)
    RETURNING s.id INTO v_sessao;
    UPDATE public.portaria_eventos e SET sessao_id = v_sessao WHERE e.wamid = v_wamid;

    IF v_provisoria THEN
        UPDATE public.portaria_eventos e SET sessao_id = v_sessao
        WHERE e.empresa_id = v_cfg.empresa_id AND e.telefone_chave = v_chave AND e.origem = 'EQUIPE_APP'
          AND e.sessao_id IS NULL AND e.momento >= v_momento - INTERVAL '24 hours'
          AND (v_fechada IS NULL OR e.momento > v_fechada OR e.recebido_em >= v_fechada);
        INSERT INTO public.portaria_entradas_pendentes_eco
            (wamid, empresa_id, sessao_id, phone_number_id, de, wa_user_id, tipo, argumento, momento)
        VALUES (v_wamid, v_cfg.empresa_id, v_sessao, btrim(p_phone_number_id), v_de, p_wa_user_id,
                'entrada', jsonb_build_object('nome_perfil', p_nome_perfil, 'tipo', p_tipo), v_momento);
    END IF;
    IF v_eco IS NOT NULL THEN
        RETURN QUERY SELECT 'HUMANO'::TEXT, v_sessao, NULL::TEXT;
        RETURN;
    END IF;
    IF NOT v_cfg.ativa OR v_cfg.modo_observacao THEN
        RETURN QUERY SELECT 'OBSERVACAO'::TEXT, v_sessao, NULL::TEXT;
        RETURN;
    END IF;
    RETURN QUERY SELECT 'NOVA_SESSAO'::TEXT, v_sessao, public.portaria_iniciar(v_sessao);
END;
$$;

-- Eco de mensagem da equipe (app WhatsApp Business ou aparelho conectado). Nada do conteúdo é
-- guardado. resultado: NUMERO_DESCONHECIDO, INVALIDO, BOT (wamid enviado pelo próprio bot),
-- DUPLICADO, HUMANO (sessão aberta passou/ficou em atendimento humano), REGISTRADO (sem sessão).
CREATE OR REPLACE FUNCTION public.portaria_registrar_eco(
    p_phone_number_id TEXT,
    p_wamid TEXT,
    p_para TEXT,
    p_para_user_id TEXT,
    p_tipo TEXT,
    p_momento TIMESTAMPTZ
)
RETURNS TABLE (resultado TEXT, sessao_id BIGINT)
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
#variable_conflict use_column
DECLARE
    v_cfg public.portaria_config%ROWTYPE;
    v_wamid TEXT := btrim(COALESCE(p_wamid, ''));
    v_chave TEXT;
    v_tipo TEXT := lower(btrim(COALESCE(p_tipo, '')));
    v_momento TIMESTAMPTZ := LEAST(COALESCE(p_momento, statement_timestamp()), statement_timestamp());
    v_inserido TEXT;
    v_sessao BIGINT;
BEGIN
    SELECT * INTO v_cfg FROM public.portaria_config c WHERE c.phone_number_id = btrim(COALESCE(p_phone_number_id, ''));
    IF NOT FOUND THEN
        RETURN QUERY SELECT 'NUMERO_DESCONHECIDO'::TEXT, NULL::BIGINT;
        RETURN;
    END IF;
    v_chave := public.portaria_chave(p_para, p_para_user_id);
    IF char_length(v_wamid) NOT BETWEEN 1 AND 200 OR v_chave IS NULL THEN
        RETURN QUERY SELECT 'INVALIDO'::TEXT, NULL::BIGINT;
        RETURN;
    END IF;
    IF v_tipo !~ '^[a-z_]{1,40}$' THEN
        v_tipo := 'desconhecido';
    END IF;
    IF EXISTS (SELECT 1 FROM public.portaria_acoes a WHERE a.wamid = v_wamid)
       OR EXISTS (SELECT 1 FROM public.portaria_eventos e WHERE e.wamid = v_wamid AND e.origem = 'BOT') THEN
        RETURN QUERY SELECT 'BOT'::TEXT, NULL::BIGINT;
        RETURN;
    END IF;

    PERFORM public.portaria_travar_conversa(v_cfg.empresa_id, v_chave);

    -- recebido_em explícito (instante da instrução): se este eco expirar a sessão antiga em
    -- portaria_sessao_aberta, encerrada_em recebe o mesmo instante e a nova conversa ainda o enxerga.
    INSERT INTO public.portaria_eventos (wamid, empresa_id, telefone_chave, origem, tipo, momento, recebido_em)
    VALUES (v_wamid, v_cfg.empresa_id, v_chave, 'EQUIPE_APP', v_tipo, v_momento, statement_timestamp())
    ON CONFLICT (wamid) DO NOTHING
    RETURNING wamid INTO v_inserido;
    IF v_inserido IS NULL THEN
        RETURN QUERY SELECT 'DUPLICADO'::TEXT, NULL::BIGINT;
        RETURN;
    END IF;

    v_sessao := public.portaria_sessao_aberta(v_cfg.empresa_id, v_chave);
    IF v_sessao IS NULL THEN
        RETURN QUERY SELECT 'REGISTRADO'::TEXT, NULL::BIGINT;
        RETURN;
    END IF;

    UPDATE public.portaria_sessoes s
    SET estado_antes_eco = CASE WHEN s.estado <> 'EM_ATENDIMENTO_HUMANO' THEN s.estado ELSE s.estado_antes_eco END,
        estado = 'EM_ATENDIMENTO_HUMANO',
        humano_assumiu_em = COALESCE(s.humano_assumiu_em, v_momento),
        ultimo_humano_em = GREATEST(COALESCE(s.ultimo_humano_em, v_momento), v_momento),
        atualizado_em = statement_timestamp()
    WHERE s.id = v_sessao;
    UPDATE public.portaria_eventos e SET sessao_id = v_sessao WHERE e.wamid = v_wamid;
    PERFORM public.portaria_cancelar_pendentes(v_sessao, 'ECO_DA_EQUIPE');
    UPDATE public.portaria_acoes
    SET eco_cancelamento_wamid = v_wamid
    WHERE sessao_id = v_sessao AND estado = 'CANCELADA' AND motivo = 'ECO_DA_EQUIPE'
      AND eco_cancelamento_wamid IS NULL;
    RETURN QUERY SELECT 'HUMANO'::TEXT, v_sessao;
END;
$$;

-- Resposta do Flow (nfm_reply). `p_wa_user_id` mantém a chave `u:<id>` quando `p_de` vem vazio.
-- `p_resposta` = response_json do Flow (cnpj, sem_cnpj,
-- nome_contato, whatsapp_contato). O token vale só se o hash (sha256) for de um token emitido para
-- esta sessão. resultado: NUMERO_DESCONHECIDO, INVALIDA, DUPLICADO, SEM_SESSAO, TOKEN_INVALIDO,
-- HUMANO, OBSERVACAO, IGNORADA (sessão em outra etapa), PEDIR_CNPJ, CONSULTAR_CNPJ, CONFIRMAR_EMPRESA.
CREATE OR REPLACE FUNCTION public.portaria_registrar_resposta_flow_interno(
    p_phone_number_id TEXT,
    p_wamid TEXT,
    p_de TEXT,
    p_wa_user_id TEXT,
    p_flow_token TEXT,
    p_resposta JSONB,
    p_momento TIMESTAMPTZ,
    p_token_e_hash BOOLEAN
)
RETURNS TABLE (resultado TEXT, sessao_id BIGINT, acao TEXT)
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
#variable_conflict use_column
DECLARE
    v_cfg public.portaria_config%ROWTYPE;
    v_s public.portaria_sessoes%ROWTYPE;
    v_wamid TEXT := btrim(COALESCE(p_wamid, ''));
    v_de TEXT := regexp_replace(COALESCE(p_de, ''), '[^0-9]', '', 'g');
    v_chave TEXT;
    v_momento TIMESTAMPTZ := LEAST(COALESCE(p_momento, statement_timestamp()), statement_timestamp());
    v_token TEXT;
    v_inserido TEXT;
    v_sessao BIGINT;
    v_cnpj TEXT;
    v_sem_cnpj BOOLEAN;
    v_nome TEXT;
    v_whats TEXT;
    v_marcas TEXT[] := '{}';
    v_cache public.portaria_cnpj_cache%ROWTYPE;
    v_contato BIGINT;
    v_formulario CONSTANT TEXT[] := ARRAY['CNPJ_INVALIDO', 'CNPJ_NAO_ENCONTRADO', 'CNPJ_INATIVO', 'CONCORRENTE',
        'SEM_CNPJ', 'CNPJ_NAO_INFORMADO', 'CONSULTA_INDISPONIVEL', 'NUMERO_DIFERENTE_DO_CADASTRO'];
    v_acao TEXT;
BEGIN
    SELECT * INTO v_cfg FROM public.portaria_config c WHERE c.phone_number_id = btrim(COALESCE(p_phone_number_id, ''));
    IF NOT FOUND THEN
        RETURN QUERY SELECT 'NUMERO_DESCONHECIDO'::TEXT, NULL::BIGINT, NULL::TEXT;
        RETURN;
    END IF;
    v_chave := public.portaria_chave(v_de, p_wa_user_id);
    IF char_length(v_wamid) NOT BETWEEN 1 AND 200 OR v_chave IS NULL
       OR p_resposta IS NULL OR jsonb_typeof(p_resposta) <> 'object' OR octet_length(p_resposta::TEXT) > 4000 THEN
        RETURN QUERY SELECT 'INVALIDA'::TEXT, NULL::BIGINT, NULL::TEXT;
        RETURN;
    END IF;
    v_token := btrim(COALESCE(NULLIF(p_flow_token, ''), p_resposta ->> 'flow_token', ''));

    PERFORM public.portaria_travar_conversa(v_cfg.empresa_id, v_chave);

    INSERT INTO public.portaria_eventos (wamid, empresa_id, telefone_chave, origem, tipo, momento)
    VALUES (v_wamid, v_cfg.empresa_id, v_chave, 'CLIENTE', 'nfm_reply', v_momento)
    ON CONFLICT (wamid) DO NOTHING
    RETURNING wamid INTO v_inserido;
    IF v_inserido IS NULL THEN
        RETURN QUERY SELECT 'DUPLICADO'::TEXT, NULL::BIGINT, NULL::TEXT;
        RETURN;
    END IF;

    v_sessao := public.portaria_sessao_aberta(v_cfg.empresa_id, v_chave);
    IF v_sessao IS NULL THEN
        RETURN QUERY SELECT 'SEM_SESSAO'::TEXT, NULL::BIGINT, NULL::TEXT;
        RETURN;
    END IF;
    UPDATE public.portaria_sessoes s
    SET ultima_entrada_em = GREATEST(s.ultima_entrada_em, v_momento), atualizado_em = statement_timestamp()
    WHERE s.id = v_sessao
    RETURNING * INTO v_s;
    UPDATE public.portaria_eventos e SET sessao_id = v_sessao WHERE e.wamid = v_wamid;

    IF (NOT p_token_e_hash AND (char_length(v_token) NOT BETWEEN 16 AND 200
            OR encode(sha256(convert_to(v_token, 'UTF8')), 'hex') <> ALL (v_s.flow_tokens_hash)))
       OR (p_token_e_hash AND (char_length(v_token) <> 64 OR v_token <> ALL (v_s.flow_tokens_hash))) THEN
        RETURN QUERY SELECT 'TOKEN_INVALIDO'::TEXT, v_sessao, NULL::TEXT;
        RETURN;
    END IF;
    -- Mesma checagem do botão: na sessão ou, numa sessão substituta humana só por eco ainda
    -- não confirmado (estado_antes_eco), em outra sessão da mesma conversa.
    IF v_s.estado = 'EM_ATENDIMENTO_HUMANO'
       AND EXISTS (SELECT 1 FROM public.portaria_acoes a JOIN public.portaria_sessoes sa ON sa.id = a.sessao_id
                   WHERE a.estado = 'ENVIANDO'
                     AND (a.sessao_id = v_sessao
                          OR (sa.empresa_id = v_cfg.empresa_id AND sa.telefone_chave = v_chave
                              AND v_s.estado_antes_eco IS NOT NULL))) THEN
        INSERT INTO public.portaria_entradas_pendentes_eco
            (wamid, empresa_id, sessao_id, phone_number_id, de, wa_user_id, tipo, argumento, momento, flow_token_hash)
        VALUES (v_wamid, v_cfg.empresa_id, v_sessao, btrim(p_phone_number_id), v_de, p_wa_user_id,
                'flow', jsonb_build_object('resposta', CASE
                    WHEN jsonb_typeof(p_resposta -> 'resposta') = 'object'
                    THEN jsonb_set(p_resposta - 'flow_token', '{resposta}', (p_resposta -> 'resposta') - 'flow_token')
                    ELSE p_resposta - 'flow_token' END), v_momento,
                CASE WHEN p_token_e_hash THEN v_token ELSE encode(sha256(convert_to(v_token, 'UTF8')), 'hex') END)
        ON CONFLICT (wamid) DO NOTHING;
        RETURN QUERY SELECT 'HUMANO'::TEXT, v_sessao, NULL::TEXT;
        RETURN;
    END IF;
    IF NOT v_cfg.ativa OR v_cfg.modo_observacao THEN
        RETURN QUERY SELECT 'OBSERVACAO'::TEXT, v_sessao, NULL::TEXT;
        RETURN;
    END IF;
    IF v_s.estado <> 'AGUARDANDO_FORMULARIO' THEN
        RETURN QUERY SELECT 'IGNORADA'::TEXT, v_sessao, NULL::TEXT;
        RETURN;
    END IF;

    v_cnpj := regexp_replace(COALESCE(p_resposta ->> 'cnpj', ''), '[^0-9]', '', 'g');
    v_sem_cnpj := lower(btrim(COALESCE(p_resposta ->> 'sem_cnpj', 'false'))) IN ('true', '1', 'sim', 'yes');
    v_nome := public.portaria_texto(p_resposta ->> 'nome_contato', 80);
    v_whats := regexp_replace(COALESCE(p_resposta ->> 'whatsapp_contato', ''), '[^0-9]', '', 'g');
    IF char_length(v_whats) NOT BETWEEN 8 AND 20 THEN
        v_whats := NULL;
    END IF;

    -- CNPJ vazio sem "não possuo CNPJ": pergunta de novo uma vez, depois segue marcado.
    IF v_cnpj = '' AND NOT v_sem_cnpj AND v_s.tentativas_cnpj = 0 AND v_s.reenvios_flow < 2 THEN
        UPDATE public.portaria_sessoes
        SET tentativas_cnpj = tentativas_cnpj + 1, reenvios_flow = reenvios_flow + 1, atualizado_em = statement_timestamp()
        WHERE id = v_sessao;
        PERFORM public.portaria_cancelar_pendentes(v_sessao, 'FORMULARIO_RECEBIDO', ARRAY['LEMBRETE', 'REENVIAR_FLOW', 'SAUDACAO_FLOW']);
        PERFORM public.portaria_enfileirar(v_sessao, 'REENVIAR_FLOW', jsonb_build_object('motivo', 'CNPJ_NAO_INFORMADO'));
        RETURN QUERY SELECT 'PEDIR_CNPJ'::TEXT, v_sessao, 'REENVIAR_FLOW'::TEXT;
        RETURN;
    END IF;

    IF v_cnpj <> '' THEN
        IF NOT public.portaria_cnpj_valido(v_cnpj) THEN
            v_marcas := array_append(v_marcas, 'CNPJ_INVALIDO');
        ELSIF EXISTS (SELECT 1 FROM public.portaria_concorrentes k
                      WHERE k.empresa_id = v_cfg.empresa_id AND k.cnpj = v_cnpj) THEN
            v_marcas := array_append(v_marcas, 'CONCORRENTE');
        END IF;
    ELSIF v_sem_cnpj THEN
        v_marcas := array_append(v_marcas, 'SEM_CNPJ');
    ELSE
        v_marcas := array_append(v_marcas, 'CNPJ_NAO_INFORMADO');
    END IF;
    IF v_whats IS NOT NULL AND public.autoos_whatsapp_chave_telefone(v_whats) IS DISTINCT FROM v_chave THEN
        v_marcas := array_append(v_marcas, 'NUMERO_DIFERENTE_DO_CADASTRO');
    END IF;

    INSERT INTO public.portaria_contatos AS pc
        (empresa_id, telefone_chave, cliente_id, cnpj, nome_contato, whatsapp_contato, marcacoes)
    VALUES
        (v_cfg.empresa_id, v_chave, v_s.cliente_id,
         CASE WHEN v_cnpj ~ '^[0-9]{14}$' THEN v_cnpj END, v_nome, v_whats, v_marcas)
    ON CONFLICT (empresa_id, telefone_chave) DO UPDATE
    SET cnpj = EXCLUDED.cnpj,
        cliente_id = COALESCE(EXCLUDED.cliente_id, pc.cliente_id),
        nome_contato = COALESCE(EXCLUDED.nome_contato, pc.nome_contato),
        whatsapp_contato = COALESCE(EXCLUDED.whatsapp_contato, pc.whatsapp_contato),
        marcacoes = EXCLUDED.marcacoes,
        razao_social = CASE WHEN pc.cnpj IS NOT DISTINCT FROM EXCLUDED.cnpj THEN pc.razao_social END,
        nome_fantasia = CASE WHEN pc.cnpj IS NOT DISTINCT FROM EXCLUDED.cnpj THEN pc.nome_fantasia END,
        situacao_cnpj = CASE WHEN pc.cnpj IS NOT DISTINCT FROM EXCLUDED.cnpj THEN pc.situacao_cnpj END,
        verificado_em = CASE WHEN pc.cnpj IS NOT DISTINCT FROM EXCLUDED.cnpj THEN pc.verificado_em END,
        atualizado_em = statement_timestamp()
    RETURNING pc.id INTO v_contato;

    UPDATE public.portaria_sessoes s
    SET contato_id = v_contato,
        nome_tratamento = COALESCE(v_nome, s.nome_tratamento),
        tentativas_cnpj = s.tentativas_cnpj + 1,
        marcacoes = ARRAY(SELECT m FROM unnest(s.marcacoes) AS u(m) WHERE NOT (m = ANY (v_formulario))) || v_marcas,
        estado = 'AGUARDANDO_CONFIRMACAO', tentativas_invalidas = 0,
        atualizado_em = statement_timestamp()
    WHERE s.id = v_sessao;
    PERFORM public.portaria_cancelar_pendentes(v_sessao, 'FORMULARIO_RECEBIDO', ARRAY['LEMBRETE', 'REENVIAR_FLOW', 'SAUDACAO_FLOW']);

    IF v_cnpj <> '' AND public.portaria_cnpj_valido(v_cnpj) THEN
        SELECT * INTO v_cache FROM public.portaria_cnpj_cache k
        WHERE k.cnpj = v_cnpj AND k.consultado_em > statement_timestamp() - INTERVAL '30 days';
        IF FOUND THEN
            v_acao := public.portaria_aplicar_consulta(v_sessao, 'ENCONTRADO', v_cache.razao_social, v_cache.nome_fantasia, v_cache.situacao);
            RETURN QUERY SELECT 'CONFIRMAR_EMPRESA'::TEXT, v_sessao, v_acao;
            RETURN;
        END IF;
        PERFORM public.portaria_enfileirar(v_sessao, 'CONSULTAR_CNPJ', jsonb_build_object('cnpj', v_cnpj));
        RETURN QUERY SELECT 'CONSULTAR_CNPJ'::TEXT, v_sessao, 'CONSULTAR_CNPJ'::TEXT;
        RETURN;
    END IF;

    PERFORM public.portaria_enfileirar(v_sessao, 'CONFIRMAR_EMPRESA', public.portaria_payload_confirmacao(v_sessao));
    RETURN QUERY SELECT 'CONFIRMAR_EMPRESA'::TEXT, v_sessao, 'CONFIRMAR_EMPRESA'::TEXT;
END;
$$;

-- A RPC pública aceita exclusivamente o token original emitido pelo Flow.
CREATE OR REPLACE FUNCTION public.portaria_registrar_resposta_flow(
    p_phone_number_id TEXT, p_wamid TEXT, p_de TEXT, p_wa_user_id TEXT,
    p_flow_token TEXT, p_resposta JSONB, p_momento TIMESTAMPTZ
)
RETURNS TABLE (resultado TEXT, sessao_id BIGINT, acao TEXT)
LANGUAGE sql VOLATILE SECURITY DEFINER SET search_path = pg_catalog, public
AS $$
    SELECT * FROM public.portaria_registrar_resposta_flow_interno(
        p_phone_number_id, p_wamid, p_de, p_wa_user_id, p_flow_token, p_resposta, p_momento, FALSE)
$$;

-- Resposta de botão ou da lista. `p_wa_user_id` mantém a chave `u:<id>` e também segue para a
-- entrada de fallback quando a sessão anterior já foi encerrada. Identificadores (definidos pelo motor ao enviar):
--   `confirmo`, `corrigir` (confirmação da empresa) e `assunto:<CODIGO>` (menu de assunto).
-- Fora de contexto vale como mensagem comum. resultado: os de `portaria_registrar_entrada` +
-- MENU_ASSUNTO, REENVIAR_FLOW.
CREATE OR REPLACE FUNCTION public.portaria_registrar_botao(
    p_phone_number_id TEXT,
    p_wamid TEXT,
    p_de TEXT,
    p_wa_user_id TEXT,
    p_id_botao TEXT,
    p_momento TIMESTAMPTZ
)
RETURNS TABLE (resultado TEXT, sessao_id BIGINT, acao TEXT)
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
#variable_conflict use_column
DECLARE
    v_cfg public.portaria_config%ROWTYPE;
    v_s public.portaria_sessoes%ROWTYPE;
    v_wamid TEXT := btrim(COALESCE(p_wamid, ''));
    v_de TEXT := regexp_replace(COALESCE(p_de, ''), '[^0-9]', '', 'g');
    v_chave TEXT;
    v_id TEXT := lower(btrim(COALESCE(p_id_botao, '')));
    v_momento TIMESTAMPTZ := LEAST(COALESCE(p_momento, statement_timestamp()), statement_timestamp());
    v_inserido TEXT;
    v_sessao BIGINT;
    v_codigo TEXT;
    v_res RECORD;
BEGIN
    SELECT * INTO v_cfg FROM public.portaria_config c WHERE c.phone_number_id = btrim(COALESCE(p_phone_number_id, ''));
    IF NOT FOUND THEN
        RETURN QUERY SELECT 'NUMERO_DESCONHECIDO'::TEXT, NULL::BIGINT, NULL::TEXT;
        RETURN;
    END IF;
    v_chave := public.portaria_chave(v_de, p_wa_user_id);
    IF char_length(v_wamid) NOT BETWEEN 1 AND 200 OR v_chave IS NULL OR char_length(v_id) > 60 THEN
        RETURN QUERY SELECT 'INVALIDA'::TEXT, NULL::BIGINT, NULL::TEXT;
        RETURN;
    END IF;

    PERFORM public.portaria_travar_conversa(v_cfg.empresa_id, v_chave);

    INSERT INTO public.portaria_eventos (wamid, empresa_id, telefone_chave, origem, tipo, momento)
    VALUES (v_wamid, v_cfg.empresa_id, v_chave, 'CLIENTE', 'botao', v_momento)
    ON CONFLICT (wamid) DO NOTHING
    RETURNING wamid INTO v_inserido;
    IF v_inserido IS NULL THEN
        RETURN QUERY SELECT 'DUPLICADO'::TEXT, NULL::BIGINT, NULL::TEXT;
        RETURN;
    END IF;

    v_sessao := public.portaria_sessao_aberta(v_cfg.empresa_id, v_chave);
    IF v_sessao IS NULL THEN
        -- Botão de uma conversa já fechada: começa como mensagem nova.
        DELETE FROM public.portaria_eventos e WHERE e.wamid = v_wamid;
        RETURN QUERY SELECT * FROM public.portaria_registrar_entrada(
            p_phone_number_id, v_wamid, v_de, p_wa_user_id, NULL, 'botao', v_momento);
        RETURN;
    END IF;
    UPDATE public.portaria_sessoes s
    SET ultima_entrada_em = GREATEST(s.ultima_entrada_em, v_momento), atualizado_em = statement_timestamp()
    WHERE s.id = v_sessao
    RETURNING * INTO v_s;
    UPDATE public.portaria_eventos e SET sessao_id = v_sessao WHERE e.wamid = v_wamid;

    IF v_s.estado <> 'EM_ATENDIMENTO_HUMANO' AND v_cfg.ativa AND NOT v_cfg.modo_observacao THEN
        IF v_s.estado = 'AGUARDANDO_CONFIRMACAO' AND v_id = 'confirmo' THEN
            UPDATE public.portaria_sessoes SET estado = 'AGUARDANDO_ASSUNTO', tentativas_invalidas = 0,
                atualizado_em = statement_timestamp() WHERE id = v_sessao;
            PERFORM public.portaria_cancelar_pendentes(v_sessao, 'CONFIRMADO');
            PERFORM public.portaria_enfileirar(v_sessao, 'MENU_ASSUNTO', jsonb_build_object('reconhecido', FALSE));
            RETURN QUERY SELECT 'MENU_ASSUNTO'::TEXT, v_sessao, 'MENU_ASSUNTO'::TEXT;
            RETURN;
        END IF;
        IF v_s.estado = 'AGUARDANDO_CONFIRMACAO' AND v_id = 'corrigir' THEN
            PERFORM public.portaria_cancelar_pendentes(v_sessao, 'CORRIGIR');
            IF v_s.reenvios_flow < 2 THEN
                UPDATE public.portaria_sessoes SET estado = 'AGUARDANDO_FORMULARIO', tentativas_invalidas = 0,
                    reenvios_flow = reenvios_flow + 1, atualizado_em = statement_timestamp() WHERE id = v_sessao;
                PERFORM public.portaria_enfileirar(v_sessao, 'REENVIAR_FLOW', jsonb_build_object('motivo', 'CORRIGIR'));
                RETURN QUERY SELECT 'REENVIAR_FLOW'::TEXT, v_sessao, 'REENVIAR_FLOW'::TEXT;
                RETURN;
            END IF;
            RETURN QUERY SELECT 'ENCAMINHADA'::TEXT, v_sessao,
                public.portaria_encaminhar(v_sessao, 'OUTRO', v_momento, 'LIMITE_DE_CORRECOES');
            RETURN;
        END IF;
        IF v_s.estado = 'AGUARDANDO_ASSUNTO' AND v_id ~ '^assunto:[a-z]{1,20}$' THEN
            v_codigo := upper(substr(v_id, 9));
            IF EXISTS (SELECT 1 FROM public.portaria_assuntos a
                       WHERE a.empresa_id = v_cfg.empresa_id AND a.codigo = v_codigo AND a.ativo) THEN
                RETURN QUERY SELECT 'ENCAMINHADA'::TEXT, v_sessao,
                    public.portaria_encaminhar(v_sessao, v_codigo, v_momento);
                RETURN;
            END IF;
        END IF;
    END IF;

    -- Mesma checagem da entrada: na sessão ou, numa sessão substituta humana só por eco ainda
    -- não confirmado (estado_antes_eco), em outra sessão da mesma conversa.
    IF v_s.estado = 'EM_ATENDIMENTO_HUMANO'
       AND EXISTS (SELECT 1 FROM public.portaria_acoes a JOIN public.portaria_sessoes sa ON sa.id = a.sessao_id
                   WHERE a.estado = 'ENVIANDO'
                     AND (a.sessao_id = v_sessao
                          OR (sa.empresa_id = v_cfg.empresa_id AND sa.telefone_chave = v_chave
                              AND v_s.estado_antes_eco IS NOT NULL))) THEN
        INSERT INTO public.portaria_entradas_pendentes_eco
            (wamid, empresa_id, sessao_id, phone_number_id, de, wa_user_id, tipo, argumento, momento)
        VALUES (v_wamid, v_cfg.empresa_id, v_sessao, btrim(p_phone_number_id), v_de, p_wa_user_id,
                'botao', jsonb_build_object('id_botao', p_id_botao), v_momento)
        ON CONFLICT (wamid) DO NOTHING;
        RETURN QUERY SELECT 'HUMANO'::TEXT, v_sessao, NULL::TEXT;
        RETURN;
    END IF;
    SELECT * INTO v_res FROM public.portaria_tratar_mensagem(v_sessao, v_momento);
    RETURN QUERY SELECT v_res.resultado, v_sessao, v_res.acao;
END;
$$;

-- ═══ RPCs do motor (service_role) ═══════════════════════════════════════════

CREATE OR REPLACE FUNCTION public.portaria_reprocessar_entradas_eco(p_sessao BIGINT)
RETURNS VOID
LANGUAGE plpgsql VOLATILE SECURITY DEFINER SET search_path = pg_catalog, public
AS $$
DECLARE v_p public.portaria_entradas_pendentes_eco%ROWTYPE;
BEGIN
    FOR v_p IN SELECT * FROM public.portaria_entradas_pendentes_eco
               WHERE sessao_id = p_sessao ORDER BY recebido_em, wamid FOR UPDATE
    LOOP
        DELETE FROM public.portaria_eventos WHERE wamid = v_p.wamid;
        DELETE FROM public.portaria_entradas_pendentes_eco WHERE wamid = v_p.wamid;
        IF v_p.tipo = 'flow' THEN
            PERFORM * FROM public.portaria_registrar_resposta_flow_interno(v_p.phone_number_id, v_p.wamid, v_p.de,
                v_p.wa_user_id, v_p.flow_token_hash, v_p.argumento -> 'resposta', v_p.momento, TRUE);
        ELSIF v_p.tipo = 'botao' THEN
            PERFORM * FROM public.portaria_registrar_botao(v_p.phone_number_id, v_p.wamid, v_p.de,
                v_p.wa_user_id, v_p.argumento ->> 'id_botao', v_p.momento);
        ELSE
            PERFORM * FROM public.portaria_registrar_entrada(v_p.phone_number_id, v_p.wamid, v_p.de,
                v_p.wa_user_id, v_p.argumento ->> 'nome_perfil', v_p.argumento ->> 'tipo', v_p.momento);
        END IF;
    END LOOP;
END;
$$;

-- Reserva ações vencidas (FOR UPDATE SKIP LOCKED). Antes de entregar, reconfere a sessão: atendimento
-- humano, sessão fechada, eco depois da criação, estado incompatível, portaria desligada ou ação
-- parada há mais de 30 min → CANCELADA. Ação ENVIANDO abandonada vira INCERTA (nunca é repetida).
-- Para Flow, gera um token novo (só o hash fica na sessão) e o devolve em `flow_token`.
CREATE OR REPLACE FUNCTION public.portaria_reservar_acoes(p_limite INTEGER DEFAULT 10, p_abandono_minutos INTEGER DEFAULT 2)
RETURNS TABLE (
    acao_id BIGINT,
    empresa_id INTEGER,
    sessao_id BIGINT,
    tipo TEXT,
    phone_number_id TEXT,
    flow_id TEXT,
    destino TEXT,
    wa_user_id TEXT,
    protocolo TEXT,
    payload JSONB,
    flow_token TEXT
)
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
#variable_conflict use_column
DECLARE
    v_a public.portaria_acoes%ROWTYPE;
    v_s public.portaria_sessoes%ROWTYPE;
    v_cfg public.portaria_config%ROWTYPE;
    v_motivo TEXT;
    v_token TEXT;
    v_payload JSONB;
    v_chave TEXT;
    v_ab RECORD;
    v_reservadas INTEGER := 0;
BEGIN
    IF p_limite IS NULL OR p_limite < 1 OR p_limite > 50 THEN
        RAISE EXCEPTION 'LIMITE_INVALIDO';
    END IF;
    IF p_abandono_minutos IS NULL OR p_abandono_minutos < 1 OR p_abandono_minutos > 60 THEN
        RAISE EXCEPTION 'ABANDONO_INVALIDO';
    END IF;

    -- Ação ENVIANDO abandonada (motor interrompido): o buffer é descartado e a ação vira INCERTA
    -- sem passar por portaria_concluir_acao. Uma sessão ainda em silêncio provisório não é
    -- restaurada aqui; a expiração da sessão a encerra e uma entrada nova do cliente é tratada
    -- normalmente. A reconciliação de FALHOU/INCERTA concluídas pelo motor está em portaria_concluir_acao.
    -- Mesma ordem de locks de portaria_concluir_acao (conversa → ação → buffer): sem o lock da
    -- conversa (não bloqueante) a ação fica para a próxima rodada, nunca se apaga o buffer antes.
    FOR v_ab IN
        SELECT a.id, a.empresa_id, a.sessao_id FROM public.portaria_acoes a
        WHERE a.estado = 'ENVIANDO'
          AND a.reservada_em < statement_timestamp() - make_interval(mins => p_abandono_minutos)
        ORDER BY a.id
    LOOP
        SELECT s.telefone_chave INTO v_chave FROM public.portaria_sessoes s WHERE s.id = v_ab.sessao_id;
        IF NOT FOUND THEN CONTINUE; END IF;
        IF NOT public.portaria_tentar_travar_conversa(v_ab.empresa_id, v_chave) THEN
            CONTINUE;
        END IF;
        PERFORM 1 FROM public.portaria_acoes a
        WHERE a.id = v_ab.id AND a.estado = 'ENVIANDO'
          AND a.reservada_em < statement_timestamp() - make_interval(mins => p_abandono_minutos)
        FOR UPDATE SKIP LOCKED;
        IF NOT FOUND THEN CONTINUE; END IF;
        DELETE FROM public.portaria_entradas_pendentes_eco WHERE sessao_id = v_ab.sessao_id;
        UPDATE public.portaria_acoes
        SET estado = 'INCERTA', concluida_em = statement_timestamp(),
            motivo = 'O motor foi interrompido durante o envio. A mensagem pode ter sido enviada.'
        WHERE id = v_ab.id;
    END LOOP;

    FOR v_a IN
        SELECT * FROM public.portaria_acoes a
        WHERE a.estado = 'PENDENTE' AND a.enviar_apos <= statement_timestamp()
        ORDER BY a.enviar_apos, a.id
    LOOP
        -- Sem LIMIT na consulta: ação cancelada ou de conversa ocupada não consome a cota.
        EXIT WHEN v_reservadas >= p_limite;
        SELECT s.telefone_chave INTO v_chave FROM public.portaria_sessoes s WHERE s.id = v_a.sessao_id;
        IF NOT FOUND THEN CONTINUE; END IF;
        -- Ordem global: advisory da conversa, ação e linha da sessão; SKIP LOCKED permanece.
        IF NOT public.portaria_tentar_travar_conversa(v_a.empresa_id, v_chave) THEN
            CONTINUE;
        END IF;
        SELECT * INTO v_a FROM public.portaria_acoes a
        WHERE a.id = v_a.id AND a.estado = 'PENDENTE' FOR UPDATE SKIP LOCKED;
        IF NOT FOUND THEN CONTINUE; END IF;
        SELECT * INTO v_s FROM public.portaria_sessoes s WHERE s.id = v_a.sessao_id FOR UPDATE SKIP LOCKED;
        IF NOT FOUND THEN
            CONTINUE;
        END IF;
        SELECT * INTO v_cfg FROM public.portaria_config c WHERE c.empresa_id = v_a.empresa_id;

        v_motivo := CASE
            WHEN v_cfg.empresa_id IS NULL OR NOT v_cfg.ativa OR v_cfg.modo_observacao THEN 'PORTARIA_DESLIGADA'
            WHEN v_s.estado IN ('EM_ATENDIMENTO_HUMANO', 'ENCERRADA', 'EXPIRADA') THEN 'SESSAO_' || v_s.estado
            WHEN v_s.ultimo_humano_em IS NOT NULL AND v_s.ultimo_humano_em >= v_a.criada_em THEN 'ECO_DA_EQUIPE'
            WHEN EXISTS (SELECT 1 FROM public.portaria_eventos e
                         WHERE e.empresa_id = v_a.empresa_id AND e.telefone_chave = v_s.telefone_chave
                           AND e.origem = 'EQUIPE_APP' AND e.recebido_em >= v_a.criada_em) THEN 'ECO_DA_EQUIPE'
            WHEN NOT public.portaria_acao_vale_no_estado(v_a.tipo, v_s.estado) THEN 'ESTADO_MUDOU'
            WHEN v_a.tipo = 'LEMBRETE' AND v_a.payload ->> 'origem' = 'AGENDADO' AND v_s.lembrete_enviado THEN 'LEMBRETE_JA_ENVIADO'
            WHEN v_a.enviar_apos < statement_timestamp() - INTERVAL '30 minutes' THEN 'FORA_DO_PRAZO'
            WHEN v_a.tipo <> 'CONSULTAR_CNPJ' AND v_s.telefone_wa IS NULL AND v_s.wa_user_id IS NULL THEN 'SEM_DESTINO'
        END;
        IF v_motivo IS NOT NULL THEN
            UPDATE public.portaria_acoes SET estado = 'CANCELADA', motivo = v_motivo, concluida_em = statement_timestamp()
            WHERE id = v_a.id;
            CONTINUE;
        END IF;

        v_token := NULL;
        v_payload := v_a.payload;
        IF v_a.tipo IN ('SAUDACAO_FLOW', 'LEMBRETE', 'REENVIAR_FLOW') THEN
            v_token := 'pt' || replace(gen_random_uuid()::TEXT, '-', '') || replace(gen_random_uuid()::TEXT, '-', '');
            UPDATE public.portaria_sessoes s
            SET flow_tokens_hash = (array_append(s.flow_tokens_hash, encode(sha256(convert_to(v_token, 'UTF8')), 'hex')))
                                   [GREATEST(1, cardinality(s.flow_tokens_hash) - 3):],
                lembrete_enviado = s.lembrete_enviado OR v_a.tipo = 'LEMBRETE',
                atualizado_em = statement_timestamp()
            WHERE s.id = v_s.id;
        END IF;
        IF v_a.tipo IN ('MENU_ASSUNTO', 'REPETIR_MENU') THEN
            v_payload := v_payload || jsonb_build_object('assuntos', COALESCE((
                SELECT jsonb_agg(jsonb_build_object('id', 'assunto:' || lower(x.codigo), 'titulo', x.rotulo,
                                                    'descricao', x.descricao) ORDER BY x.ordem, x.id)
                FROM public.portaria_assuntos x
                WHERE x.empresa_id = v_a.empresa_id AND x.ativo), '[]'::JSONB));
        END IF;

        v_payload := jsonb_build_object(
            'empresa_nome', (SELECT em.nome FROM public.empresas em WHERE em.id = v_a.empresa_id)
        ) || v_payload || jsonb_build_object(
            'abertura_hoje', public.portaria_abertura_hoje(v_cfg.horario, v_cfg.feriados, v_cfg.fuso, statement_timestamp()),
            'proxima_abertura_hoje', public.portaria_proxima_abertura_hoje(v_cfg.horario, v_cfg.feriados, v_cfg.fuso, statement_timestamp()),
            'horario_config', v_cfg.horario,
            'fuso', v_cfg.fuso)
        -- Empresa do cliente (não a empresa que atende), para o link wa.me da PASSAGEM.
        || CASE WHEN v_a.tipo = 'PASSAGEM' THEN jsonb_build_object('cliente_empresa_nome', (
                SELECT COALESCE(NULLIF(btrim(pc.razao_social), ''), NULLIF(btrim(pc.nome_fantasia), ''))
                FROM public.portaria_sessoes sx
                LEFT JOIN public.portaria_contatos pc ON pc.id = sx.contato_id AND pc.empresa_id = sx.empresa_id
                WHERE sx.id = v_a.sessao_id))
           ELSE '{}'::JSONB END;

        UPDATE public.portaria_acoes SET estado = 'ENVIANDO', reservada_em = statement_timestamp() WHERE id = v_a.id;
        v_reservadas := v_reservadas + 1;

        acao_id := v_a.id;
        empresa_id := v_a.empresa_id;
        sessao_id := v_a.sessao_id;
        tipo := v_a.tipo;
        phone_number_id := v_cfg.phone_number_id;
        flow_id := v_cfg.flow_id;
        destino := v_s.telefone_wa;
        wa_user_id := v_s.wa_user_id;
        protocolo := v_s.protocolo;
        payload := v_payload;
        flow_token := v_token;
        RETURN NEXT;
    END LOOP;
END;
$$;

-- Recupera a confirmação da empresa que a consulta de CNPJ não enfileirou porque a sessão estava
-- humana (provisoriamente) quando ela voltou: portaria_aplicar_consulta atualizou o contato mas
-- não enfileirou. Chamada com a conversa travada, na restauração da sessão e na conclusão da
-- própria consulta (que pode ser a última a concluir). Em AGUARDANDO_CONFIRMACAO, com a consulta
-- concluída e sem nenhuma confirmação pendente, em envio ou já enviada depois da última consulta
-- (uma confirmação de um envio anterior do formulário não vale), enfileira CONFIRMAR_EMPRESA.
CREATE OR REPLACE FUNCTION public.portaria_recuperar_confirmacao(p_sessao BIGINT)
RETURNS VOID
LANGUAGE plpgsql
VOLATILE
SET search_path = pg_catalog, public
AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM public.portaria_sessoes s
               WHERE s.id = p_sessao AND s.estado = 'AGUARDANDO_CONFIRMACAO')
       AND EXISTS (SELECT 1 FROM public.portaria_acoes a
                   WHERE a.sessao_id = p_sessao AND a.tipo = 'CONSULTAR_CNPJ' AND a.estado = 'ENVIADA')
       AND NOT EXISTS (SELECT 1 FROM public.portaria_acoes a
                       WHERE a.sessao_id = p_sessao
                         AND ((a.tipo = 'CONSULTAR_CNPJ' AND a.estado IN ('PENDENTE', 'ENVIANDO'))
                              OR (a.tipo IN ('CONFIRMAR_EMPRESA', 'REPETIR_CONFIRMACAO')
                                  AND a.estado IN ('PENDENTE', 'ENVIANDO', 'ENVIADA', 'INCERTA')
                                  AND a.id > COALESCE((SELECT max(c.id) FROM public.portaria_acoes c
                                                       WHERE c.sessao_id = p_sessao
                                                         AND c.tipo = 'CONSULTAR_CNPJ'), 0)))) THEN
        PERFORM public.portaria_enfileirar(p_sessao, 'CONFIRMAR_EMPRESA',
                                           public.portaria_payload_confirmacao(p_sessao));
    END IF;
END;
$$;

-- Reconciliação do silêncio provisório de uma sessão (chamada com a conversa travada). Restaura a
-- sessão quando ela ficou humana só por ecos que viraram BOT; `p_acao_excluida` é a ação que acaba de
-- concluir (não conta como envio em andamento).
CREATE OR REPLACE FUNCTION public.portaria_reconciliar_silencio(p_sessao BIGINT, p_acao_excluida BIGINT)
RETURNS VOID
LANGUAGE plpgsql
VOLATILE
SET search_path = pg_catalog, public
AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM public.portaria_eventos e
                   WHERE e.sessao_id = p_sessao AND e.origem = 'EQUIPE_APP')
       AND NOT EXISTS (SELECT 1 FROM public.portaria_acoes a
                       WHERE a.sessao_id = p_sessao AND a.id <> p_acao_excluida
                         AND a.estado = 'ENVIANDO' AND a.tipo <> 'CONSULTAR_CNPJ')
       AND EXISTS (SELECT 1 FROM public.portaria_sessoes s
                   WHERE s.id = p_sessao AND s.estado = 'EM_ATENDIMENTO_HUMANO'
                     AND s.estado_antes_eco IS NOT NULL) THEN
        -- As marcas são derivadas dos ecos EQUIPE_APP restantes da sessão; assim
        -- um eco reclassificado não contamina a janela de 24 h, e ecos genuínos ficam.
        UPDATE public.portaria_sessoes s
        SET humano_assumiu_em = (SELECT min(e.momento) FROM public.portaria_eventos e
                                 WHERE e.sessao_id = s.id AND e.origem = 'EQUIPE_APP'),
            ultimo_humano_em = (SELECT max(e.momento) FROM public.portaria_eventos e
                                WHERE e.sessao_id = s.id AND e.origem = 'EQUIPE_APP')
        WHERE s.id = p_sessao;
        UPDATE public.portaria_sessoes s
        SET estado = s.estado_antes_eco,
            estado_antes_eco = NULL,
            atualizado_em = statement_timestamp()
        WHERE s.id = p_sessao AND s.estado = 'EM_ATENDIMENTO_HUMANO';
        -- Reabre o que qualquer eco já reclassificado como BOT cancelou, se a ação
        -- ainda vale no estado restaurado (um formulário já recebido encerra a etapa
        -- e a deixa de fora); lembrete enviado ou já pendente nunca volta.
        UPDATE public.portaria_acoes a
        SET estado = 'PENDENTE', motivo = NULL, concluida_em = NULL,
            eco_cancelamento_wamid = NULL
        FROM public.portaria_sessoes s
        WHERE a.sessao_id = p_sessao AND s.id = a.sessao_id
          AND a.estado = 'CANCELADA'
          AND a.eco_cancelamento_wamid IS NOT NULL
          AND EXISTS (SELECT 1 FROM public.portaria_eventos e
                      WHERE e.wamid = a.eco_cancelamento_wamid
                        AND e.sessao_id = a.sessao_id AND e.origem = 'BOT')
          AND public.portaria_acao_vale_no_estado(a.tipo, s.estado)
          AND NOT (a.tipo = 'LEMBRETE' AND s.lembrete_enviado)
          AND (a.tipo <> 'LEMBRETE' OR NOT EXISTS (
              SELECT 1 FROM public.portaria_acoes p
              WHERE p.sessao_id = a.sessao_id AND p.tipo = 'LEMBRETE'
                AND p.estado IN ('PENDENTE', 'ENVIANDO')));
        PERFORM public.portaria_recuperar_confirmacao(p_sessao);
        PERFORM public.portaria_reprocessar_entradas_eco(p_sessao);
    END IF;
END;
$$;

-- Conclusão de uma ação reservada: ENVIADA (com wamid, salvo CONSULTAR_CNPJ), FALHOU ou INCERTA.
-- INCERTA nunca é repetida sozinha. Conclusão tardia (ação já varrida) não muda nada.
-- resultado: CONCLUIDA ou IGNORADA.
DROP FUNCTION IF EXISTS public.portaria_concluir_acao(BIGINT, TEXT, TEXT, TEXT);
CREATE OR REPLACE FUNCTION public.portaria_concluir_acao(
    p_acao BIGINT,
    p_estado TEXT,
    p_wamid TEXT,
    p_erro TEXT DEFAULT NULL,
    p_wamids_extras TEXT[] DEFAULT NULL
)
RETURNS TEXT
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_a public.portaria_acoes%ROWTYPE;
    v_wamid TEXT := NULLIF(btrim(COALESCE(p_wamid, '')), '');
    v_wamids TEXT[] := '{}';
    v_extra TEXT;
    v_chave TEXT;
    v_empresa INTEGER;
    v_substitutas BIGINT[] := '{}';
    v_sub BIGINT;
BEGIN
    IF p_estado IS NULL OR p_estado NOT IN ('ENVIADA', 'FALHOU', 'INCERTA') THEN
        RAISE EXCEPTION 'ESTADO_INVALIDO';
    END IF;
    IF v_wamid IS NOT NULL AND char_length(v_wamid) > 200 THEN
        RAISE EXCEPTION 'WAMID_INVALIDO';
    END IF;
    IF v_wamid IS NOT NULL THEN
        v_wamids := array_append(v_wamids, v_wamid);
    END IF;
    IF p_wamids_extras IS NOT NULL THEN
        FOREACH v_extra IN ARRAY p_wamids_extras LOOP
            v_extra := NULLIF(btrim(COALESCE(v_extra, '')), '');
            IF v_extra IS NULL THEN CONTINUE; END IF;
            IF char_length(v_extra) > 200 THEN
                RAISE EXCEPTION 'WAMID_INVALIDO';
            END IF;
            IF NOT (v_extra = ANY (v_wamids)) THEN
                v_wamids := array_append(v_wamids, v_extra);
            END IF;
        END LOOP;
    END IF;
    -- Ordem global: advisory lock da conversa antes de qualquer lock/UPDATE da sessão.
    -- Lemos a chave sem lock; a ação é então relida com lock após serializar a conversa.
    SELECT a.empresa_id, s.telefone_chave INTO v_empresa, v_chave
    FROM public.portaria_acoes a JOIN public.portaria_sessoes s ON s.id = a.sessao_id
    WHERE a.id = p_acao;
    IF NOT FOUND THEN RETURN 'IGNORADA'; END IF;
    PERFORM public.portaria_travar_conversa(v_empresa, v_chave);
    SELECT * INTO v_a FROM public.portaria_acoes WHERE id = p_acao FOR UPDATE;
    IF NOT FOUND OR v_a.estado <> 'ENVIANDO' THEN
        RETURN 'IGNORADA';
    END IF;
    IF p_estado = 'ENVIADA' AND v_a.tipo <> 'CONSULTAR_CNPJ' AND v_wamid IS NULL THEN
        RAISE EXCEPTION 'WAMID_OBRIGATORIO';
    END IF;

    UPDATE public.portaria_acoes
    SET estado = p_estado,
        wamid = CASE WHEN p_estado = 'ENVIADA' THEN v_wamid END,
        enviada_em = CASE WHEN p_estado = 'ENVIADA' THEN statement_timestamp() END,
        concluida_em = statement_timestamp(),
        motivo = CASE WHEN p_estado = 'ENVIADA' THEN NULL ELSE public.portaria_texto(p_erro, 300) END
    WHERE id = p_acao;

    IF p_estado = 'ENVIADA' AND cardinality(v_wamids) > 0 THEN
        UPDATE public.portaria_sessoes SET ultimo_bot_em = statement_timestamp(), atualizado_em = statement_timestamp()
        WHERE id = v_a.sessao_id
        RETURNING telefone_chave INTO v_chave;
        INSERT INTO public.portaria_eventos (wamid, empresa_id, sessao_id, telefone_chave, origem, tipo, momento)
        SELECT w, v_a.empresa_id, v_a.sessao_id, v_chave, 'BOT', lower(v_a.tipo), statement_timestamp()
        FROM unnest(v_wamids) AS w
        ON CONFLICT (wamid) DO NOTHING;
        -- O eco pode chegar antes da confirmação. Reclassifica sempre os wamids
        -- confirmados (inclusive cartão de contato extra); aguarda outras ações ENVIANDO antes de decidir se sobrou humano.
        -- Inclui o eco que se anexou a uma sessão substituta da mesma conversa (a sessão do envio foi
        -- encerrada enquanto a ação ainda estava ENVIANDO e uma mensagem do cliente abriu outra).
        WITH reclassificados AS (
            UPDATE public.portaria_eventos ev SET origem = 'BOT', tipo = lower(v_a.tipo)
            WHERE ev.wamid = ANY (v_wamids) AND ev.origem = 'EQUIPE_APP'
              AND (ev.sessao_id = v_a.sessao_id
                   OR ev.sessao_id IN (SELECT s.id FROM public.portaria_sessoes s
                                       WHERE s.empresa_id = v_a.empresa_id AND s.telefone_chave = v_chave)
                   -- Eco que chegou sem nenhuma sessão aberta (a do envio já encerrada, a substituta ainda
                   -- não criada): fica com sessao_id NULL e é identificado pela empresa e pela conversa.
                   OR (ev.sessao_id IS NULL AND ev.empresa_id = v_a.empresa_id AND ev.telefone_chave = v_chave))
            RETURNING ev.sessao_id
        )
        SELECT COALESCE(array_agg(DISTINCT r.sessao_id) FILTER (WHERE r.sessao_id <> v_a.sessao_id), '{}')
        INTO v_substitutas FROM reclassificados r;
    END IF;
    -- Cartão de contato da PASSAGEM: vira ação própria, reservada depois desta conclusão.
    -- Assim a reserva refaz as checagens de silêncio e não envia o cartão se a equipe
    -- assumiu a conversa enquanto o texto da PASSAGEM estava sendo enviado.
    IF v_a.tipo = 'PASSAGEM' AND p_estado = 'ENVIADA'
       AND COALESCE(v_a.payload ->> 'whatsapp_encaminhamento_telefone', '') ~ '^[0-9]{10,15}$'
       AND NOT EXISTS (SELECT 1 FROM public.portaria_acoes c
                       WHERE c.sessao_id = v_a.sessao_id AND c.tipo = 'CARTAO_CONTATO' AND c.id > v_a.id) THEN
        PERFORM public.portaria_enfileirar(v_a.sessao_id, 'CARTAO_CONTATO', v_a.payload);
    END IF;
    -- Reconciliação do silêncio provisório: roda em qualquer conclusão de mensagem
    -- (ENVIADA, FALHOU ou INCERTA), não só na ENVIADA; o buffer só é apagado depois.
    -- Só restaura quando a sessão ficou humana por um eco provisório (estado_antes_eco
    -- gravado), sem eco EQUIPE_APP restante e sem outro envio em andamento. Uma sessão
    -- que nasceu humana (eco anterior à sessão) não tem estado_antes_eco e nunca é
    -- restaurada aqui: o estado e as marcas humanas ficam como estão.
    IF v_a.tipo <> 'CONSULTAR_CNPJ' THEN
        PERFORM public.portaria_reconciliar_silencio(v_a.sessao_id, v_a.id);
    ELSE
        -- A consulta pode ser a última a concluir: a sessão já foi restaurada por outra ação e a
        -- confirmação só ficou faltando porque esta consulta ainda estava ENVIANDO.
        PERFORM public.portaria_recuperar_confirmacao(v_a.sessao_id);
    END IF;
    -- Sessão substituta (conversa reaberta antes da conclusão): restaurada se ficou humana só por esse eco.
    -- Só descarta as entradas guardadas quando nenhum envio da conversa está mais em andamento.
    FOREACH v_sub IN ARRAY v_substitutas LOOP
        PERFORM public.portaria_reconciliar_silencio(v_sub, v_a.id);
        IF EXISTS (SELECT 1 FROM public.portaria_sessoes s WHERE s.id = v_sub AND s.estado = 'EM_ATENDIMENTO_HUMANO')
           AND NOT EXISTS (SELECT 1 FROM public.portaria_acoes a
                           JOIN public.portaria_sessoes sx ON sx.id = a.sessao_id
                           WHERE sx.empresa_id = v_a.empresa_id AND sx.telefone_chave = v_chave
                             AND a.id <> v_a.id
                             AND a.estado = 'ENVIANDO' AND a.tipo <> 'CONSULTAR_CNPJ') THEN
            DELETE FROM public.portaria_entradas_pendentes_eco WHERE sessao_id = v_sub;
        END IF;
    END LOOP;
    -- Se um eco humano genuíno venceu a corrida, as entradas ficam silenciosas e são
    -- descartadas, mas só depois que nenhum envio da sessão está mais em andamento.
    -- Nunca persistimos o conteúdo para além desta decisão.
    IF EXISTS (SELECT 1 FROM public.portaria_sessoes s WHERE s.id = v_a.sessao_id AND s.estado = 'EM_ATENDIMENTO_HUMANO')
       AND NOT EXISTS (SELECT 1 FROM public.portaria_acoes a
                       WHERE a.sessao_id = v_a.sessao_id AND a.id <> v_a.id
                         AND a.estado = 'ENVIANDO' AND a.tipo <> 'CONSULTAR_CNPJ') THEN
        DELETE FROM public.portaria_entradas_pendentes_eco WHERE sessao_id = v_a.sessao_id;
    END IF;
    RETURN 'CONCLUIDA';
END;
$$;

CREATE OR REPLACE FUNCTION public.portaria_cnpj_cache_obter(p_cnpj TEXT)
RETURNS TABLE (cnpj TEXT, razao_social TEXT, nome_fantasia TEXT, situacao TEXT, municipio TEXT, uf TEXT, fonte TEXT, consultado_em TIMESTAMPTZ)
LANGUAGE sql STABLE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
    SELECT k.cnpj, k.razao_social, k.nome_fantasia, k.situacao, k.municipio, k.uf, k.fonte, k.consultado_em
    FROM public.portaria_cnpj_cache k
    WHERE k.cnpj = regexp_replace(COALESCE(p_cnpj, ''), '[^0-9]', '', 'g')
      AND k.consultado_em > statement_timestamp() - INTERVAL '30 days'
$$;

CREATE OR REPLACE FUNCTION public.portaria_cnpj_cache_gravar(
    p_cnpj TEXT,
    p_razao_social TEXT,
    p_nome_fantasia TEXT,
    p_situacao TEXT,
    p_municipio TEXT,
    p_uf TEXT,
    p_fonte TEXT
)
RETURNS VOID
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_cnpj TEXT := regexp_replace(COALESCE(p_cnpj, ''), '[^0-9]', '', 'g');
    v_uf TEXT := upper(btrim(COALESCE(p_uf, '')));
BEGIN
    IF NOT public.portaria_cnpj_valido(v_cnpj) THEN
        RAISE EXCEPTION 'CNPJ_INVALIDO';
    END IF;
    IF upper(COALESCE(p_fonte, '')) NOT IN ('BRASILAPI', 'RECEITAWS') THEN
        RAISE EXCEPTION 'FONTE_INVALIDA';
    END IF;
    INSERT INTO public.portaria_cnpj_cache AS k (cnpj, razao_social, nome_fantasia, situacao, municipio, uf, fonte, consultado_em)
    VALUES (v_cnpj, public.portaria_texto(p_razao_social, 200), public.portaria_texto(p_nome_fantasia, 200),
            upper(public.portaria_texto(p_situacao, 60)), public.portaria_texto(p_municipio, 100),
            CASE WHEN v_uf ~ '^[A-Z]{2}$' THEN v_uf END, upper(p_fonte), statement_timestamp())
    ON CONFLICT (cnpj) DO UPDATE
    SET razao_social = EXCLUDED.razao_social, nome_fantasia = EXCLUDED.nome_fantasia, situacao = EXCLUDED.situacao,
        municipio = EXCLUDED.municipio, uf = EXCLUDED.uf, fonte = EXCLUDED.fonte, consultado_em = EXCLUDED.consultado_em;
END;
$$;

-- Resultado da consulta de CNPJ feita pelo motor para uma sessão (ação CONSULTAR_CNPJ).
-- `p_cnpj_consultado` é o valor da ação original; se o contato já mudou de CNPJ, o retorno é ignorado.
-- p_resultado: ENCONTRADO (grava também o cache, se a fonte vier), NAO_ENCONTRADO ou INDISPONIVEL.
-- resultado: CONFIRMAR_EMPRESA, IGNORADA (sessão em outra etapa ou sem CNPJ) ou SEM_SESSAO.
CREATE OR REPLACE FUNCTION public.portaria_registrar_consulta_cnpj(
    p_sessao BIGINT,
    p_cnpj_consultado TEXT,
    p_resultado TEXT,
    p_razao_social TEXT DEFAULT NULL,
    p_nome_fantasia TEXT DEFAULT NULL,
    p_situacao TEXT DEFAULT NULL,
    p_municipio TEXT DEFAULT NULL,
    p_uf TEXT DEFAULT NULL,
    p_fonte TEXT DEFAULT NULL
)
RETURNS TEXT
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_s public.portaria_sessoes%ROWTYPE;
    v_cnpj TEXT;
BEGIN
    IF p_resultado IS NULL OR p_resultado NOT IN ('ENCONTRADO', 'NAO_ENCONTRADO', 'INDISPONIVEL') THEN
        RAISE EXCEPTION 'RESULTADO_INVALIDO';
    END IF;
    SELECT * INTO v_s FROM public.portaria_sessoes WHERE id = p_sessao;
    IF NOT FOUND THEN
        RETURN 'SEM_SESSAO';
    END IF;
    PERFORM public.portaria_travar_conversa(v_s.empresa_id, v_s.telefone_chave);
    SELECT * INTO v_s FROM public.portaria_sessoes WHERE id = p_sessao FOR UPDATE;
    SELECT pc.cnpj INTO v_cnpj FROM public.portaria_contatos pc WHERE pc.id = v_s.contato_id AND pc.empresa_id = v_s.empresa_id;
    IF v_cnpj IS NULL OR v_cnpj IS DISTINCT FROM regexp_replace(COALESCE(p_cnpj_consultado, ''), '[^0-9]', '', 'g') THEN
        RETURN 'IGNORADA';
    END IF;
    IF p_resultado = 'ENCONTRADO' AND p_fonte IS NOT NULL THEN
        PERFORM public.portaria_cnpj_cache_gravar(v_cnpj, p_razao_social, p_nome_fantasia, p_situacao, p_municipio, p_uf, p_fonte);
    END IF;
    RETURN COALESCE(public.portaria_aplicar_consulta(p_sessao, p_resultado, p_razao_social, p_nome_fantasia, p_situacao), 'IGNORADA');
END;
$$;

-- `account_update` com ACCOUNT_OFFBOARDED (ou número desconectado): desliga a portaria do número,
-- cancela a fila e avisa a equipe. `p_identificador` = waba_id ou phone_number_id.
-- Devolve quantas configurações foram desligadas agora.
CREATE OR REPLACE FUNCTION public.portaria_marcar_offboarded(p_identificador TEXT, p_motivo TEXT)
RETURNS INTEGER
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_id TEXT := btrim(COALESCE(p_identificador, ''));
    v_empresa INTEGER;
    v_n INTEGER := 0;
BEGIN
    IF v_id !~ '^[0-9]{1,40}$' THEN
        RETURN 0;
    END IF;
    FOR v_empresa IN
        UPDATE public.portaria_config c SET ativa = FALSE
        WHERE (c.waba_id = v_id OR c.phone_number_id = v_id) AND c.ativa
        RETURNING c.empresa_id
    LOOP
        UPDATE public.portaria_acoes a
        SET estado = 'CANCELADA', motivo = 'PORTARIA_DESCONECTADA', concluida_em = statement_timestamp()
        WHERE a.empresa_id = v_empresa AND a.estado = 'PENDENTE';
        INSERT INTO public.portal_alertas (empresa_id, equipamento_id, tipo, titulo, detalhe)
        VALUES (v_empresa, NULL, 'PORTARIA_DESCONECTADA',
                'Portaria: número desconectado da API do WhatsApp',
                left('A portaria foi desligada. Motivo informado pela Meta: '
                     || COALESCE(public.portaria_texto(p_motivo, 200), 'não informado'), 600));
        v_n := v_n + 1;
    END LOOP;
    RETURN v_n;
END;
$$;

-- ═══ Manutenção (service_role; agendar no motor ou no pg_cron) ══════════════

-- Marca formulário abandonado (AGUARDANDO_FORMULARIO sem mensagem do cliente por
-- atraso + 2 × lembrete_apos_min) e expira sessões abertas sem mensagem do cliente e sem eco da
-- equipe por `sessao_expira_horas`. Cancela as ações pendentes das expiradas.
CREATE OR REPLACE FUNCTION public.portaria_expirar_sessoes()
RETURNS TABLE (expiradas INTEGER, abandonos INTEGER)
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
#variable_conflict use_column
DECLARE
    v_s RECORD;
    v_expiradas INTEGER := 0;
    v_abandonos INTEGER := 0;
BEGIN
    FOR v_s IN
        SELECT s.id, s.empresa_id, s.telefone_chave, s.estado, s.marcacoes,
               GREATEST(s.ultima_entrada_em, COALESCE(s.ultimo_humano_em, s.ultima_entrada_em))
                   < statement_timestamp() - make_interval(hours => c.sessao_expira_horas) AS vencida,
               s.ultima_entrada_em < statement_timestamp()
                   - make_interval(secs => c.atraso_primeira_resposta_s, mins => 2 * c.lembrete_apos_min) AS parada
        FROM public.portaria_sessoes s
        JOIN public.portaria_config c ON c.empresa_id = s.empresa_id
        WHERE s.estado NOT IN ('ENCERRADA', 'EXPIRADA')
        ORDER BY s.id
    LOOP
        -- Advisory da conversa sem esperar (a reserva percorre em outra ordem; esperar poderia
        -- gerar deadlock entre os lotes). Conversa ocupada fica para a próxima varredura.
        IF NOT public.portaria_tentar_travar_conversa(v_s.empresa_id, v_s.telefone_chave) THEN
            CONTINUE;
        END IF;
        SELECT s.id, s.estado, s.marcacoes,
               GREATEST(s.ultima_entrada_em, COALESCE(s.ultimo_humano_em, s.ultima_entrada_em))
                   < statement_timestamp() - make_interval(hours => c.sessao_expira_horas) AS vencida,
               s.ultima_entrada_em < statement_timestamp()
                   - make_interval(secs => c.atraso_primeira_resposta_s, mins => 2 * c.lembrete_apos_min) AS parada
        INTO v_s
        FROM public.portaria_sessoes s JOIN public.portaria_config c ON c.empresa_id = s.empresa_id
        WHERE s.id = v_s.id AND s.estado NOT IN ('ENCERRADA', 'EXPIRADA')
        FOR UPDATE OF s SKIP LOCKED;
        IF NOT FOUND THEN CONTINUE; END IF;
        IF v_s.vencida THEN
            IF v_s.estado = 'AGUARDANDO_FORMULARIO' AND NOT ('FORMULARIO_ABANDONADO' = ANY (v_s.marcacoes)) THEN
                v_abandonos := v_abandonos + 1;
            END IF;
            PERFORM public.portaria_expirar_sessao(v_s.id);
            v_expiradas := v_expiradas + 1;
        ELSIF v_s.parada AND v_s.estado = 'AGUARDANDO_FORMULARIO'
              AND NOT public.portaria_bot_ocupado(v_s.id) THEN
            IF public.portaria_marcar_abandono(v_s.id) THEN
                v_abandonos := v_abandonos + 1;
            END IF;
        END IF;
    END LOOP;
    RETURN QUERY SELECT v_expiradas, v_abandonos;
END;
$$;

-- LGPD: apaga sessões, eventos e ações com mais de `retencao_meses` (padrão 12) por empresa,
-- cache de CNPJ com mais de 30 dias e contadores de protocolo antigos. `portaria_contatos` fica
-- enquanto houver relação comercial (exclusão a pedido, pela tela).
CREATE OR REPLACE FUNCTION public.portaria_limpar_retencao()
RETURNS TABLE (sessoes INTEGER, eventos INTEGER, acoes INTEGER, cache_cnpj INTEGER)
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
#variable_conflict use_column
DECLARE
    v_sessoes INTEGER;
    v_eventos INTEGER;
    v_acoes INTEGER;
    v_cache INTEGER;
BEGIN
    DELETE FROM public.portaria_acoes a
    USING public.portaria_config c
    WHERE c.empresa_id = a.empresa_id
      AND a.criada_em < statement_timestamp() - make_interval(months => c.retencao_meses)
      AND a.estado NOT IN ('PENDENTE', 'ENVIANDO');
    GET DIAGNOSTICS v_acoes = ROW_COUNT;

    DELETE FROM public.portaria_eventos ev
    USING public.portaria_config c
    WHERE c.empresa_id = ev.empresa_id
      AND ev.recebido_em < statement_timestamp() - make_interval(months => c.retencao_meses);
    GET DIAGNOSTICS v_eventos = ROW_COUNT;

    -- Apaga as ações da sessão em cascata.
    DELETE FROM public.portaria_sessoes s
    USING public.portaria_config c
    WHERE c.empresa_id = s.empresa_id
      AND COALESCE(s.encerrada_em, GREATEST(s.ultima_entrada_em, COALESCE(s.ultimo_humano_em, s.ultima_entrada_em)))
          < statement_timestamp() - make_interval(months => c.retencao_meses);
    GET DIAGNOSTICS v_sessoes = ROW_COUNT;

    DELETE FROM public.portaria_cnpj_cache k WHERE k.consultado_em < statement_timestamp() - INTERVAL '30 days';
    GET DIAGNOSTICS v_cache = ROW_COUNT;

    DELETE FROM public.portaria_protocolos p
    WHERE p.dia < (statement_timestamp() - INTERVAL '3 days')::DATE
      AND NOT EXISTS (SELECT 1 FROM public.portaria_sessoes s WHERE s.empresa_id = p.empresa_id
                        AND s.protocolo LIKE 'PT-' || to_char(p.dia, 'YYMMDD') || '-%');

    RETURN QUERY SELECT v_sessoes, v_eventos, v_acoes, v_cache;
END;
$$;

-- ═══ RPC da tela (desktop; o comando Rust confere a permissão e passa a empresa da sessão) ══

-- resultado: ENCERRADA ou JA_FECHADA. Erros sem detalhe de outra empresa.
CREATE OR REPLACE FUNCTION public.portaria_encerrar_sessao(p_empresa INTEGER, p_sessao BIGINT, p_profile INTEGER)
RETURNS TEXT
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_s public.portaria_sessoes%ROWTYPE;
BEGIN
    IF NOT EXISTS (SELECT 1 FROM public.security_profiles p
                   WHERE p.id = p_profile AND p.empresa_id = p_empresa AND COALESCE(p.ativo, TRUE)) THEN
        RAISE EXCEPTION 'PERFIL_INVALIDO';
    END IF;
    SELECT * INTO v_s FROM public.portaria_sessoes s WHERE s.id = p_sessao AND s.empresa_id = p_empresa;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'SESSAO_NAO_ENCONTRADA';
    END IF;
    PERFORM public.portaria_travar_conversa(v_s.empresa_id, v_s.telefone_chave);
    SELECT * INTO v_s FROM public.portaria_sessoes s WHERE s.id = p_sessao FOR UPDATE;
    IF v_s.estado IN ('ENCERRADA', 'EXPIRADA') THEN
        RETURN 'JA_FECHADA';
    END IF;
    UPDATE public.portaria_sessoes
    SET estado = 'ENCERRADA', encerrada_em = statement_timestamp(), encerrada_por_profile_id = p_profile,
        atualizado_em = statement_timestamp()
    WHERE id = p_sessao;
    DELETE FROM public.portaria_entradas_pendentes_eco WHERE sessao_id = p_sessao;
    PERFORM public.portaria_cancelar_pendentes(p_sessao, 'SESSAO_ENCERRADA');
    RETURN 'ENCERRADA';
END;
$$;

-- ═══ Permissões ═════════════════════════════════════════════════════════════
ALTER TABLE portaria_config ENABLE ROW LEVEL SECURITY;
ALTER TABLE portaria_assuntos ENABLE ROW LEVEL SECURITY;
ALTER TABLE portaria_concorrentes ENABLE ROW LEVEL SECURITY;
ALTER TABLE portaria_contatos ENABLE ROW LEVEL SECURITY;
ALTER TABLE portaria_sessoes ENABLE ROW LEVEL SECURITY;
ALTER TABLE portaria_protocolos ENABLE ROW LEVEL SECURITY;
ALTER TABLE portaria_eventos ENABLE ROW LEVEL SECURITY;
ALTER TABLE portaria_acoes ENABLE ROW LEVEL SECURITY;
ALTER TABLE portaria_cnpj_cache ENABLE ROW LEVEL SECURITY;
ALTER TABLE portaria_entradas_pendentes_eco ENABLE ROW LEVEL SECURITY;

-- Sem políticas e sem concessões: só o dono (o papel das migrations, que é o do app desktop) e as
-- funções SECURITY DEFINER acima tocam as tabelas. Funções: EXECUTE só para o dono, exceto as RPCs
-- do webhook/motor/manutenção, concedidas a service_role (Edge Functions).
DO $$
DECLARE
    v_role TEXT;
    v_obj RECORD;
    v_servico CONSTANT TEXT[] := ARRAY[
        'portaria_empresa_do_numero', 'portaria_wamid_do_envio_central', 'portaria_registrar_entrada', 'portaria_registrar_eco',
        'portaria_registrar_resposta_flow', 'portaria_registrar_botao', 'portaria_reservar_acoes',
        'portaria_concluir_acao', 'portaria_cnpj_cache_obter', 'portaria_cnpj_cache_gravar',
        'portaria_registrar_consulta_cnpj', 'portaria_marcar_offboarded', 'portaria_expirar_sessoes',
        'portaria_limpar_retencao'];
BEGIN
    FOR v_obj IN
        SELECT c.oid::regclass::TEXT AS nome, c.relkind
        FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE n.nspname = 'public' AND c.relkind IN ('r', 'S')
          AND (c.relname LIKE 'portaria\_%' ESCAPE '\')
    LOOP
        EXECUTE format('REVOKE ALL ON %s %s FROM PUBLIC',
                       CASE WHEN v_obj.relkind = 'S' THEN 'SEQUENCE' ELSE 'TABLE' END, v_obj.nome);
        FOREACH v_role IN ARRAY ARRAY['anon', 'authenticated', 'service_role'] LOOP
            IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = v_role) THEN
                EXECUTE format('REVOKE ALL ON %s %s FROM %I',
                               CASE WHEN v_obj.relkind = 'S' THEN 'SEQUENCE' ELSE 'TABLE' END, v_obj.nome, v_role);
            END IF;
        END LOOP;
    END LOOP;

    FOR v_obj IN
        SELECT p.oid::regprocedure::TEXT AS assinatura, p.proname
        FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace
        WHERE n.nspname = 'public' AND p.proname LIKE 'portaria\_%' ESCAPE '\'
    LOOP
        EXECUTE format('REVOKE ALL ON FUNCTION %s FROM PUBLIC', v_obj.assinatura);
        FOREACH v_role IN ARRAY ARRAY['anon', 'authenticated', 'service_role'] LOOP
            IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = v_role) THEN
                EXECUTE format('REVOKE ALL ON FUNCTION %s FROM %I', v_obj.assinatura, v_role);
            END IF;
        END LOOP;
        IF v_obj.proname = ANY (v_servico) AND EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'service_role') THEN
            EXECUTE format('GRANT EXECUTE ON FUNCTION %s TO service_role', v_obj.assinatura);
        END IF;
    END LOOP;
END;
$$;
