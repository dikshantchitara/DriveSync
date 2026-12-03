DriveSync portable build
========================

Give someone only this file: DriveSync.exe

First launch next to it will create:
  Microsoft.Web.WebView2.Core.dll
  Microsoft.Web.WebView2.WinForms.dll
  WebView2Loader.dll
  rclone.exe
  portable.txt
  config.json / exclude.txt / logs\  (after they use the app)

No separate rclone or UI folder install is required.

Needs on the other PC:
  - Windows 10 or 11 (includes .NET Framework 4.x)
  - Microsoft Edge WebView2 Runtime (already on most PCs with Edge)
  - Internet access for Google sign-in and Drive uploads

Optional:
  - WinFsp only if they want a Drive letter (G:). Upload/copy works without it.

Do not copy your own config.json if it contains your Google client secret.
A fresh DriveSync.exe starts with empty settings; the other person signs in themselves.
