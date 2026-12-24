-- Portaria: menu enxuto da empresa 1 e fim do cartão de contato no encaminhamento (24/12/2026).
--
-- 1. chk_portaria_assuntos_codigo passa a aceitar EQUIPAMENTOS.
-- 2. Empresa 1 (BMI): ORCAMENTO, INSUMOS e FINANCEIRO ficam inativos (sem apagar, preserva histórico);
--    menu ativo: Comercial e Vendas (Aline), Suporte Técnico (Suporte), Equipamentos (Suporte),
--    Projetos (Medeiros), Outros (Medeiros). Só mexe se a empresa 1 existir e já tiver assuntos,
--    para não quebrar bancos de teste vazios nem criar assunto solto.
-- 3. portaria_concluir_acao deixa de enfileirar CARTAO_CONTATO ao concluir a PASSAGEM.
--    O restante da função é idêntico ao da 0074 (SECURITY DEFINER, search_path fixo, locks).
--
-- portaria_semear_assuntos (assuntos padrão de empresas novas) fica como está: continua semeando
-- os 7 assuntos originais, que a empresa pode editar na tela Portaria > Assuntos.
-- Idempotente: pode ser reaplicada sem erro e sem efeito extra.

-- 1. Novo código de assunto
ALTER TABLE public.portaria_assuntos DROP CONSTRAINT IF EXISTS chk_portaria_assuntos_codigo;
ALTER TABLE public.portaria_assuntos ADD CONSTRAINT chk_portaria_assuntos_codigo CHECK (codigo IN (
    'ORCAMENTO', 'INSUMOS', 'COMERCIAL', 'FINANCEIRO', 'TECNICO', 'EQUIPAMENTOS', 'PROJETOS', 'OUTRO'));

-- 2. Menu da empresa 1
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM public.empresas WHERE id = 1)
       AND EXISTS (SELECT 1 FROM public.portaria_assuntos WHERE empresa_id = 1) THEN
        UPDATE public.portaria_assuntos
        SET ativo = false, atualizado_em = CURRENT_TIMESTAMP
        WHERE empresa_id = 1 AND codigo IN ('ORCAMENTO', 'INSUMOS', 'FINANCEIRO') AND ativo;

        UPDATE public.portaria_assuntos SET
            ordem = 1, rotulo = 'Comercial e Vendas', responsaveis = ARRAY['Aline'],
            whatsapp_encaminhamento_nome = 'Aline BMI', whatsapp_encaminhamento_telefone = '5571984214556',
            ativo = true, atualizado_em = CURRENT_TIMESTAMP
        WHERE empresa_id = 1 AND codigo = 'COMERCIAL';

        UPDATE public.portaria_assuntos SET
            ordem = 2, rotulo = 'Suporte Técnico', responsaveis = ARRAY['técnicos'],
            whatsapp_encaminhamento_nome = 'Suporte BMI', whatsapp_encaminhamento_telefone = '5571981650801',
            ativo = true, atualizado_em = CURRENT_TIMESTAMP
        WHERE empresa_id = 1 AND codigo = 'TECNICO';

        INSERT INTO public.portaria_assuntos (
            empresa_id, codigo, rotulo, descricao, responsaveis,
            whatsapp_encaminhamento_nome, whatsapp_encaminhamento_telefone, ordem, ativo
        ) VALUES (
            1, 'EQUIPAMENTOS', 'Equipamentos', NULL, ARRAY['técnicos'],
            'Suporte BMI', '5571981650801', 3, true
        )
        ON CONFLICT (empresa_id, codigo) DO UPDATE SET
            ordem = EXCLUDED.ordem, rotulo = EXCLUDED.rotulo, descricao = EXCLUDED.descricao,
            responsaveis = EXCLUDED.responsaveis,
            whatsapp_encaminhamento_nome = EXCLUDED.whatsapp_encaminhamento_nome,
            whatsapp_encaminhamento_telefone = EXCLUDED.whatsapp_encaminhamento_telefone,
            ativo = EXCLUDED.ativo, atualizado_em = CURRENT_TIMESTAMP;

        UPDATE public.portaria_assuntos SET
            ordem = 4, rotulo = 'Projetos', descricao = 'RFID e coletor de dados', responsaveis = ARRAY['Medeiros'],
            whatsapp_encaminhamento_nome = 'Medeiros', whatsapp_encaminhamento_telefone = '5571982235050',
            ativo = true, atualizado_em = CURRENT_TIMESTAMP
        WHERE empresa_id = 1 AND codigo = 'PROJETOS';

        UPDATE public.portaria_assuntos SET
            ordem = 5, rotulo = 'Outros', responsaveis = ARRAY['Medeiros'],
            whatsapp_encaminhamento_nome = 'Medeiros', whatsapp_encaminhamento_telefone = '5571982235050',
            ativo = true, atualizado_em = CURRENT_TIMESTAMP
        WHERE empresa_id = 1 AND codigo = 'OUTRO';
    END IF;
END;
$$;

-- 3. Sem cartão de contato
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
    -- Cartão de contato da PASSAGEM: não é mais enfileirado (decisão de 24/12/2026).
    -- O encaminhamento fica só com a mensagem de protocolo e o link wa.me.
    -- O tipo CARTAO_CONTATO continua válido nas constraints para ações antigas.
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

-- Mantém as permissões da 0074: só service_role executa (CREATE OR REPLACE preserva a ACL; reforço idempotente).
REVOKE ALL ON FUNCTION public.portaria_concluir_acao(BIGINT, TEXT, TEXT, TEXT, TEXT[]) FROM PUBLIC;
DO $$
DECLARE
    v_role TEXT;
BEGIN
    FOREACH v_role IN ARRAY ARRAY['anon', 'authenticated'] LOOP
        IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = v_role) THEN
            EXECUTE format('REVOKE ALL ON FUNCTION public.portaria_concluir_acao(BIGINT, TEXT, TEXT, TEXT, TEXT[]) FROM %I', v_role);
        END IF;
    END LOOP;
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'service_role') THEN
        GRANT EXECUTE ON FUNCTION public.portaria_concluir_acao(BIGINT, TEXT, TEXT, TEXT, TEXT[]) TO service_role;
    END IF;
END;
$$;
