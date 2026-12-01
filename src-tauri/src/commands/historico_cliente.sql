WITH empresa AS (
    SELECT e.id
    FROM security_profiles p
    JOIN empresas e ON e.id = p.empresa_id AND LOWER(e.status) = 'ativo'
    WHERE p.id = $1 AND p.ativo = true
),
cliente AS (
    SELECT c.id, c.empresa_id, c.nome, c.tipo_pessoa, c.nome_fantasia, c.razao_social
    FROM clientes c JOIN empresa ON empresa.id = c.empresa_id
    WHERE c.id = $2
),
os AS (
    SELECT e.id, e.marca, e.modelo, e.serial_number, e.status,
           e.data_entrada, e.data_saida, e.defeito_relatado, e.data_pronto,
           COALESCE(e.atualizado_em::text, e.data_entrada, '') COLLATE "C" AS movimentacao,
           COALESCE('serial:' || NULLIF(UPPER(BTRIM(e.serial_number,
               U&'\0009\000A\000B\000C\000D\0020\00A0\1680\2000\2001\2002\2003\2004\2005\2006\2007\2008\2009\200A\2028\2029\202F\205F\3000\FEFF')), ''),
               'os:' || e.id) AS chave
    FROM cliente c JOIN equipamentos e ON {criterio}
)
