-- 返工单保存结构化生成参数（migration 0027）。
--
-- 参数按用户提交的 JSON 对象原样保留，用于后续重做时复核；旧记录保持 NULL。
ALTER TABLE review_note ADD COLUMN parameters_json TEXT;
