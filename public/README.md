# NearMount Windows — Herkese Açık Dağıtım

Windows sürümleri `NearMount/nearmount-windows` deposundan yayınlanır.

```text
public/
├── README.md
├── manifest.json
├── latest/manifest.json
└── releases/0.1.2/
    ├── RELEASE_NOTES.md
    ├── manifest.json
    ├── windows/
    │   ├── NearMount-Setup-0.1.2.exe
    │   └── SHA256SUMS.txt
    └── licenses/
        ├── LICENSE.txt           NearMount · MIT · Metin Altıkardeş
        ├── Dokan-LGPL-3.0.txt
        ├── Dokan-MIT.txt
        └── Bilesenler.txt
```

`tools/publish-public.ps1 -Version <sürüm>` çıktıları `dist/windows` içinden yukarıdaki ağaca taşır, SHA-256 toplamını ve manifesti üretir.

Doğrulama:
```powershell
Get-FileHash .\NearMount-Setup-0.1.2.exe -Algorithm SHA256
```

