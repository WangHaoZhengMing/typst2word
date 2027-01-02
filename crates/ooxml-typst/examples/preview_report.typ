// 方式 1：直接预览未修改的 `.otml` 文件（推荐用于 `xml2dsl` 导出的文件）
#import "../templates/ooxml.typ": preview

#preview(read("report.otml"))
