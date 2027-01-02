---
default: minor
area: search
issues: [3214]
---

Searching inside files (`content:`) also finds text in files saved in Windows' own encoding, such as GBK or Big5, and in UTF-16 files without a byte order mark

<!-- zh-TW -->

搜尋檔案內容（`content:`）也找得到以 Windows 系統編碼（例如 Big5、GBK）儲存的檔案，以及沒有 BOM 的 UTF-16 檔案裡的文字

<!-- zh-CN -->

搜索文件内容（`content:`）也能找到以 Windows 系统编码（例如 GBK、Big5）保存的文件，以及没有 BOM 的 UTF-16 文件里的文字
