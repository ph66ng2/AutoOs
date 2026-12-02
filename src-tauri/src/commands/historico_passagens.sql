, passagens AS (
    SELECT id, status, data_entrada, data_saida, defeito_relatado
    FROM os
    WHERE chave = $3
),
totais AS (
    SELECT COUNT(*) AS total FROM passagens
),
pagina AS (
    SELECT LEAST($4::bigint, GREATEST(0, (total - 1) / $5::bigint)) AS indice
    FROM totais
),
itens AS (
    SELECT * FROM passagens
    ORDER BY data_entrada COLLATE "C" DESC NULLS LAST, id DESC
    LIMIT $5 OFFSET (SELECT indice * $5 FROM pagina)
)
SELECT EXISTS (SELECT 1 FROM empresa),
       (SELECT json_build_object(
           'total', totais.total, 'pagina', pagina.indice + 1, 'por_pagina', $5,
           'passagens', COALESCE((SELECT json_agg(itens ORDER BY data_entrada COLLATE "C" DESC NULLS LAST, id DESC)
                                    FROM itens), '[]'::json))
        FROM cliente CROSS JOIN totais CROSS JOIN pagina)
