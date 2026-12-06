---
default: patch
---

Global search no longer lists a folder again on every change inside it: a huge folder a program keeps adding to (hundreds of thousands of files) is looked over about once a minute instead of every few seconds, which ends the constant disk activity and the memory going up and down. New files there are still found right away. (#884)

<!-- zh-TW -->
全電腦搜尋不再因資料夾內每次變動就把整個資料夾重新列一遍：程式不停寫入的超大資料夾（數十萬個檔案）改成約每分鐘檢查一次，不再每幾秒一次，持續的磁碟活動和記憶體忽高忽低也隨之消失；新檔案照樣立刻搜尋得到。 (#884)

<!-- zh-CN -->
全电脑搜索不再因文件夹内每次变动就把整个文件夹重新列一遍：程序不停写入的超大文件夹（数十万个文件）改为约每分钟检查一次，不再每几秒一次，持续的磁盘活动和内存忽高忽低也随之消失；新文件照样立刻能搜到。 (#884)
