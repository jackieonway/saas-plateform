-- 当前接口目录增加可编辑备注；保留已执行的 0001 和既有业务数据。
-- NULL 表示尚未初始化描述，显式空串表示管理员清空，启动同步不重新填充。
ALTER TABLE public.api_operations ADD COLUMN remarks text;
ALTER TABLE public.api_operations ADD CONSTRAINT api_operations_remarks_length CHECK (remarks IS NULL OR char_length(remarks)<=1000);
COMMENT ON COLUMN public.api_operations.remarks IS '接口用途与注意事项；NULL为尚未初始化，空串为显式清空';
