-- 清理旧版遗留的本地占位文本模型配置（migration 0021）。
-- 只删指向默认本地占位 127.0.0.1:8080/local-text 且启用的 models/text 覆盖；
-- 删除后按默认配置 + 当前 .env 里的云端供应商密钥自动路由，不再报 SDW_TEXT_KEY 缺失。
DELETE FROM config_item
WHERE kind = 'models'
  AND name = 'text'
  AND json_valid(value_json)
  AND COALESCE(json_extract(value_json, '$.enabled'), 0) = 1
  AND COALESCE(NULLIF(json_extract(value_json, '$.provider'), ''), 'openai_compatible') = 'openai_compatible'
  AND COALESCE(NULLIF(json_extract(value_json, '$.base_url'), ''), 'http://127.0.0.1:8080/v1')
      IN ('http://127.0.0.1:8080/v1', 'http://127.0.0.1:8080/v1/')
  AND COALESCE(NULLIF(json_extract(value_json, '$.model'), ''), 'local-text') = 'local-text';
