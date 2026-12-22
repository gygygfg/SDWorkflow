-- 项目创作脚手架：题材、世界、人物、场景、画风与生成约束。
ALTER TABLE project ADD COLUMN creative_json TEXT NOT NULL DEFAULT '{}';
