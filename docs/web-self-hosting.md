# Tự host Speech Bee dưới dạng Web App (Windows 10/11)

Phiên bản Web Server (`speech-bee-server`) giữ nguyên toàn bộ phần lõi Rust và đầy đủ **6 màn hình** của Speech Bee (**VietSub và Thuyết Minh**, **Text to Speech**, **Speech to Text**, **Quản lý giọng**, **Dung lượng**, **Cài đặt**), chạy trực tiếp trên máy chủ Windows 10/11 (tận dụng nguyên các engine `vieneu.exe`, `llama-server.exe`, `ffmpeg.exe`, `onnxruntime-directml`) để bạn truy cập từ trình duyệt trên Mac, điện thoại, hoặc máy cấu hình yếu.

## 1. Yêu cầu trên máy chủ Windows 10/11 x64

- **Node.js 24** (kèm npm)
- **Rust** (theo `rust-toolchain.toml`, cài qua `rustup`)
- **Visual Studio Build Tools** (chọn mục *Desktop development with C++*)
- *(Nếu dùng VietSub và Thuyết Minh)* Card đồ họa **NVIDIA ≥ 12 GB VRAM**, **32 GB RAM**, ~18 GB ổ trống.

## 2. Tải engine & mô hình AI (chỉ làm một lần)

Nếu máy bạn đã cài bản Speech Bee desktop trước đó, bạn có thể trỏ thẳng biến `SPEECH_BEE_HOME` tới thư mục chứa `engines/` và `models/` để dùng chung. Nếu chạy mới từ mã nguồn:

```bash
npm install
npm run download-ai               # Engine đọc + mô hình chép lời (~1 GB)

# Tùy chọn: tải sẵn phần lồng tiếng (~14 GB), hoặc tải ngay trên giao diện web
npm run download-dubbing
# Thêm phần tiếng Trung (~1 GB):
npm run download-dubbing -- --chinese
```

## 3. Build và chạy Web Server

### Build bản phát hành (khuyên dùng)

```bash
npm run web:build
```

Lệnh này build giao diện React vào `dist/` và tạo tệp chạy `src-tauri/target/release/speech-bee-server.exe`.

### Khởi động máy chủ

- **Chỉ chạy trên máy hiện tại** (`http://127.0.0.1:3000`):
  ```bash
  .\src-tauri\target\release\speech-bee-server.exe
  ```
- **Mở cho các thiết bị trong mạng LAN** (PC/Mac/điện thoại cùng Wi-Fi):
  ```bash
  .\src-tauri\target\release\speech-bee-server.exe --lan --port 3000
  ```
- **Bật mã truy cập (khuyên dùng khi mở LAN hoặc qua Cloudflare Tunnel / Tailscale):**
  ```bash
  .\src-tauri\target\release\speech-bee-server.exe --lan --port 3000 --token "mat-khau-cua-ban"
  ```

### Chạy khi phát triển (hot-reload giao diện)

Mở 2 cửa sổ terminal:

```bash
# Terminal 1: chạy backend Rust trên cổng 3000
npm run web:server -- --port 3000

# Terminal 2: chạy Vite dev server trên cổng 1420 (tự proxy /api sang cổng 3000)
npm run dev
```

Sau đó mở `http://localhost:1420` trên trình duyệt.

## 4. Tùy chọn dòng lệnh và biến môi trường

| Cờ CLI | Biến môi trường | Mặc định | Tác dụng |
|---|---|---|---|
| `--host <ip>` | `SPEECH_BEE_HOST` | `127.0.0.1` | Địa chỉ lắng nghe |
| `--lan` | — | — | Tương đương `--host 0.0.0.0` |
| `--port <cổng>` | `SPEECH_BEE_PORT` | `3000` | Cổng HTTP |
| `--web-dir <thư-mục>` | `SPEECH_BEE_WEB_DIR` | Tự tìm `dist/` | Thư mục chứa giao diện đã build |
| `--token <mã>` | `SPEECH_BEE_TOKEN` | *(tắt)* | Bật màn hình khóa bằng mã truy cập |
| — | `SPEECH_BEE_HOME` | Tự tìm `engines/` | Thư mục chứa `engines/` và `models/` |
| — | `SPEECH_BEE_DATA_DIR` | `%LOCALAPPDATA%\vn.speechbee.desktop` | Thư mục lưu `speech-bee.db`, bản đọc, bản lồng tiếng và tệp tải lên |

> Mặc định trên Windows, Web Server dùng **chung thư mục dữ liệu** `%LOCALAPPDATA%\vn.speechbee.desktop` với bản desktop (nên không chạy song song cả bản desktop và web server cùng lúc). Nếu muốn tách riêng, đặt biến `SPEECH_BEE_DATA_DIR`.

## 5. Khác biệt tiện ích trên bản Web

- **Hai cách đưa tệp vào:**
  1. **Tải lên từ trình duyệt / kéo thả:** Phù hợp cho tệp Word, audio, phụ đề, hoặc video lẻ từ điện thoại/Mac. Tệp tải lên được stream thẳng xuống ổ đĩa (không ngốn RAM).
  2. **Chọn tệp / thư mục trực tiếp trên máy chủ:** Bấm **Chọn tệp trên máy chủ** hoặc **Chọn thư mục** để trỏ thẳng tới phim bộ có sẵn trên ổ đĩa máy Windows (ví dụ `D:\Phim\...`) mà không cần upload qua mạng.
- **Xem và tải kết quả ngay trên trình duyệt:**
  - Âm thanh đọc (`Text to Speech`) và văn bản chép lời (`Speech to Text`) tải trực tiếp về máy client.
  - Video lồng tiếng/Vietsub hỗ trợ **xem trực tiếp trong trình duyệt** (HTTP Range seeking mượt mà) và tải file video / phụ đề `.srt` về máy.
- **Cập nhật engine/mô hình AI:** Vẫn tải và cập nhật trực tiếp ngay trong tab **Cài đặt → Cập nhật** và màn **VietSub và Thuyết Minh**.

## 6. Truy cập an toàn từ xa (ngoài mạng LAN)

1. Luôn bật `--token "<mã-mạnh>"`.
2. Không mở port trực tiếp ra Internet nếu không có HTTPS; hãy dùng **Tailscale** hoặc **Cloudflare Tunnel** (`cloudflared tunnel --url http://127.0.0.1:3000`).
