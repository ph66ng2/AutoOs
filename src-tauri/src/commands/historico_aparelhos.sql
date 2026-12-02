, aparelhos AS (
    SELECT chave,
           (ARRAY_AGG(id ORDER BY data_entrada COLLATE "C" DESC NULLS LAST, id DESC))[1] AS ultima_os,
           MAX(id) AS maior_os,
           MAX(movimentacao) AS ultima_movimentacao,
           COUNT(*) AS passagens,
           COUNT(*) FILTER (WHERE NULLIF(data_pronto, '') IS NOT NULL) AS servicos_feitos,
           BOOL_OR($3 = '' OR STRPOS(LOWER(CONCAT_WS(' ', marca, modelo)), LOWER($3)) > 0
                OR STRPOS(LOWER(serial_number), LOWER($3)) > 0
                OR LOWER($3) IN (id::text, 'os ' || id, 'os #' || id, '#' || id)) AS corresponde
    FROM os
    GROUP BY chave
),
totais AS (
    SELECT COUNT(*) AS total_aparelhos, COALESCE(SUM(passagens), 0) AS total_os,
           COALESCE(SUM(servicos_feitos), 0) AS total_servicos,
           COUNT(*) FILTER (WHERE corresponde) AS total_filtrado
    FROM aparelhos
),
pagina AS (
    SELECT LEAST($4::bigint, GREATEST(0, (total_filtrado - 1) / $5::bigint)) AS indice
    FROM totais
),
selecionados AS (
    SELECT * FROM aparelhos
    WHERE corresponde
    ORDER BY ultima_movimentacao DESC, maior_os DESC
    LIMIT $5 OFFSET (SELECT indice * $5 FROM pagina)
),
itens AS (
    SELECT a.chave, e.marca, e.modelo, e.serial_number AS serial, e.status AS status_atual,
           a.ultima_movimentacao, a.passagens, a.servicos_feitos, a.maior_os
    FROM selecionados a
    JOIN equipamentos e ON e.id = a.ultima_os AND e.empresa_id = (SELECT empresa_id FROM cliente)
)
SELECT EXISTS (SELECT 1 FROM empresa),
       (SELECT json_build_object(
           'nome', CASE WHEN c.tipo_pessoa = 'PJ'
               THEN COALESCE(NULLIF(c.nome_fantasia, ''), NULLIF(c.razao_social, ''), NULLIF(c.nome, ''), '—')
               ELSE COALESCE(NULLIF(c.nome, ''), '—') END,
           'total_aparelhos', totais.total_aparelhos, 'total_os', totais.total_os,
           'total_servicos', totais.total_servicos, 'total_filtrado', totais.total_filtrado,
           'pagina', pagina.indice + 1, 'por_pagina', $5,
           'aparelhos', COALESCE((SELECT json_agg(to_jsonb(itens) - 'maior_os' ORDER BY ultima_movimentacao DESC, maior_os DESC) FROM itens), '[]'::json))
        FROM cliente c CROSS JOIN totais CROSS JOIN pagina)
