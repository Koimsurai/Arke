---
default: patch
area: files
issues: [3223]
---

Deleting a folder of many files right after Arke starts takes the slow way less often: the drive's Recycle Bin is summed while the folder is, instead of after it

<!-- zh-TW -->
剛啟動 Arke 就刪除有很多檔案的資料夾時，較少改走很慢的刪除方式：計算資料夾大小的同時就統計該磁碟的回收筒，不再等算完才開始

<!-- zh-CN -->
刚启动 Arke 就删除有很多文件的文件夹时，较少改走很慢的删除方式：计算文件夹大小的同时就统计该磁盘的回收站，不再等算完才开始
