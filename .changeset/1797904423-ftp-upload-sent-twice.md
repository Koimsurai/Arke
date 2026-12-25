---
default: patch
area: network
issues: [2927]
---

Fix uploads to an FTP server arriving damaged, or failing with "The server isn't responding", when the server paused while receiving, and check the size of each file after it is uploaded

<!-- zh-TW -->
修正上傳到 FTP 伺服器時，伺服器中途停頓會讓檔案損壞，或出現「伺服器沒有回應」而失敗；每個檔案上傳後也會核對大小

<!-- zh-CN -->
修复上传到 FTP 服务器时，服务器中途停顿会让文件损坏，或出现“服务器没有响应”而失败；每个文件上传后也会核对大小
