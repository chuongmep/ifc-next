# Đọc IFC nhanh hơn 100 lần: 50 phương án

Ngày 23/12/2026. Máy đo: Windows 11, CPU Intel 20 luồng, SSD, file đã nằm trong bộ nhớ đệm của hệ điều hành.

> **Cập nhật cùng ngày:** bước 1 đã làm trong ifcnext. Mục lục tự lưu vào thư mục cache của người dùng, không nằm cạnh file. Số đo thật của bản đã làm nằm ở [cuối bài](#bước-1-đã-làm).

## Kết luận

1. **Đạt mốc 100 lần ở hầu hết việc hằng ngày trên file lớn:** mở lại, hỏi dữ liệu, lưu một chỉnh sửa. Đã đo trên file Revit 117 MB.
2. **Không đạt được khi đọc trọn một file lần đầu.** ifcnext đang quét 117 MB trong 25 ms, tức khoảng 4,7 GB/giây. Nhanh gấp 100 nghĩa là 470 GB/giây, quá sức bộ nhớ của máy tính thường. Muốn vượt mốc phải **tránh đọc**, không phải đọc nhanh hơn.
3. **Không cần phá quy tắc IFC.** File `.ifc` vẫn là bản gốc hợp lệ. Phần tăng tốc nằm trong một file phụ, xoá đi lúc nào cũng dựng lại được.
4. **Tiết kiệm tiền nhiều nhất** là chỉ tải phần cần đọc và chỉ lưu phần thay đổi giữa các phiên bản.

### Đo được trên file Revit thật

| Việc | Hôm nay | Cách mới | Nhanh hơn | File 23 MB |
|---|--:|--:|--:|--:|
| Mở và tra một phần tử | 24,9 ms | 0,083 ms | **300×** | 200× |
| Đếm theo tầng | 44,4 ms | 0,175 ms | **254×** | 75× |
| Đếm theo loại | 34,1 ms | 0,097 ms | **352×** | 62× |
| Lọc tường ngoài theo thuộc tính | 56,1 ms | 0,077 ms | **726×** | 223× |
| Lưu một chỉnh sửa | 90–183 ms | 0,3–0,7 ms | **khoảng 250–290×** | 39× |
| Dữ liệu phải tải để đọc thuộc tính | 117 MB | 1,8 MB | **66× ít hơn** | 69× ít hơn |
| Lưu 11 phiên bản | 1.287 MB | 28,9 MB | **45× ít hơn** | chưa đo |

"Hôm nay" là ifcnext sau đợt tối ưu này, **không** phải phần mềm chậm hơn đem ra so. Thời gian đo bên trong chương trình; chạy bằng dòng lệnh còn thêm khoảng 20 ms khởi động. Câu trả lời của hai cách giống nhau trong mọi phép đo.

File nhỏ được lợi ít hơn, vì đọc thẳng vốn đã nhanh.

### Cấu trúc lại IFC mà vẫn đúng quy tắc

Tôi gộp các phần tử hình học trùng nhau, bỏ phần không ai dùng, đánh số lại và xếp dữ liệu công trình lên trước, hình học ra sau.

| | 117 MB | 23 MB |
|---|--:|--:|
| Dung lượng sau khi gọn | 81,2 MB (−31%) | 18,0 MB (−23%) |
| Số phần tử | 1.122.928 → 549.536 | 448.324 → 350.101 |
| Thuộc tính của cấu kiện khác bản gốc | 0 / 9.559 | 0 / 783 |
| Dữ liệu 3D xuất ra | giống từng byte | giống từng byte |
| Phần công trình (không hình học) | 11% file | 8% file |

Bản thử đầu tiên gộp quá tay: nó gộp cả những thứ IFC đòi mỗi chủ một bản, và cả hai hình giống nhau nhưng khác màu. Bản cuối loại trừ các trường hợp đó. Bất kỳ công cụ nào làm việc này cũng phải có danh sách loại trừ như vậy.

## 50 phương án

- **IFC:** ✔ file vẫn là IFC hợp lệ. ◻ nằm ở file phụ, file IFC không đổi. ✖ định dạng riêng, phải xuất ngược ra IFC.
- **Cơ sở:** **Đo** = đo ở đây. *Nguồn* = số của người khác. Ước = suy luận, chưa kiểm chứng.

### A. Không đọc lại thứ đã đọc

| # | Phương án | IFC | Hiệu quả | Cơ sở | Công sức |
|--:|---|:-:|---|---|---|
| 1 | Chỉ mục lưu sẵn, chỉ kiểm tra ô nào được đọc tới | ◻ | 300× khi mở và tra một phần tử | **Đo** | Nhỏ |
| 2 | Chỉ mục lưu sẵn như hiện có, kiểm tra toàn bộ khi mở | ◻ | 2,8× (8,9 ms) | **Đo** | Đã có |
| 3 | Tự tạo chỉ mục ngay lần mở đầu | ◻ | Lần hai trở đi hưởng số 1 | Ước | Nhỏ |
| 4 | Bảng tra GlobalId → phần tử lưu sẵn | ◻ | Bỏ được việc đọc mọi phần tử | Ước | Nhỏ |
| 5 | Bảng "ai trỏ tới ai" lưu sẵn | ◻ | Xoá, tìm quan hệ không cần quét file | Ước | Nhỏ |
| 6 | Nhận ra file theo mã băm nội dung, dùng chung chỉ mục giữa mọi người | ◻ | Một người dựng, cả nhóm dùng | Ước | Nhỏ |
| 7 | Chỉ quét lại đoạn đã đổi | ◻ | Tỉ lệ với phần sửa | Ước | Vừa |
| 8 | Máy chủ giữ mô hình mở sẵn | ◻ | Bỏ cả thời gian khởi động | Ước | Đã có một phần |
| 9 | Lưu câu trả lời theo mã file và câu hỏi | ◻ | Câu hỏi lặp lại gần như tức thì | Ước | Nhỏ |
| 10 | Bộ lọc Bloom cho GlobalId, tên | ◻ | Biết ngay file nào không chứa thứ cần tìm | Ước | Nhỏ |

### B. Sắp xếp lại IFC, vẫn đúng quy tắc

| # | Phương án | IFC | Hiệu quả | Cơ sở | Công sức |
|--:|---|:-:|---|---|---|
| 11 | Gộp phần tử trùng, có danh sách loại trừ | ✔ | Cùng 12 và 13: nhỏ hơn 23–31% | **Đo** | Vừa |
| 12 | Bỏ phần tử không ai dùng | ✔ | 196–7.837 phần tử | **Đo** | Nhỏ |
| 13 | Đánh số lại liền nhau | ✔ | Bảng tra gọn hơn | Đo chung với 11 | Nhỏ |
| 14 | Dữ liệu công trình trước, hình học sau | ✔ | Đọc riêng phần đầu: 15,6 ms thay vì 44,4 ms | **Đo** | Nhỏ |
| 15 | Hình lặp lại dùng `IfcRepresentationMap` | ✔ | Lớn với đồ đạc, thiết bị | *Speckle: >60%* [1] | Vừa |
| 16 | Tìm hình giống nhau nhưng viết khác (xoay, dời) | ✔ | Bổ sung cho 15 | *Bài báo* [2] | Lớn |
| 17 | Ghi số gọn, giữ đúng giá trị | ✔ | Ước 3–8% dung lượng | Ước | Nhỏ |
| 18 | Mặt tam giác, đa giác thay cho `IfcFacetedBrep` | ✔ | Lớn với file cũ; IFC4 trở lên | Ước | Vừa |
| 19 | Xếp phần tử theo tầng, theo vùng | ✔ | Đọc một tầng không đụng tầng khác | Ước | Vừa |
| 20 | Mục lục đặt trong chú thích `/* */` cuối file | ✔ | Một file duy nhất, không cần file phụ | **Đo**: ifcnext đọc đúng; phần mềm khác chưa thử | Nhỏ |

### C. Trả lời câu hỏi không cần chạm vào IFC

| # | Phương án | IFC | Hiệu quả | Cơ sở | Công sức |
|--:|---|:-:|---|---|---|
| 21 | Bảng cột: mỗi thuộc tính một cột, giá trị lặp chỉ lưu một lần | ◻ | **254–726×**; 2,2 MB cho file 117 MB | **Đo** | Vừa |
| 22 | Mục lục cột cố định thay cho JSON | ◻ | Đưa file nhỏ lên gần 100× | Ước | Nhỏ |
| 23 | Tính sẵn tổng theo tầng, loại, vật liệu | ◻ | Bảng khối lượng tức thì | Ước | Nhỏ |
| 24 | Nén cột FastLanes, ALP, FSST | ◻ | Nhỏ hơn và giải nén nhanh hơn Parquet | *Bài báo* [3] | Lớn |
| 25 | Kho Parquet cho nhiều dự án, hỏi bằng DuckDB | ◻ | Hỏi hàng nghìn mô hình một lúc | Ước | Đã xuất được Parquet |
| 26 | Bitmap cho giá trị ít loại (tầng, đúng/sai) | ◻ | Lọc nhiều điều kiện cùng lúc | Ước | Vừa |
| 27 | Cây không gian lưu sẵn | ◻ | Tìm theo vùng, va chạm, tầm nhìn | Ước | Vừa |
| 28 | Lưu lưới 3D đã dựng | ◻ | Bỏ hẳn bước dựng 0,3 giây | Ước | Vừa |

### D. Trả ít tiền hơn

| # | Phương án | IFC | Hiệu quả | Cơ sở | Công sức |
|--:|---|:-:|---|---|---|
| 29 | `.ifczip` | ✔ | Nhỏ hơn 4,1×, nhưng giải nén một luồng mất 322 ms | **Đo** | Đã có |
| 30 | zstd chia khung, đọc được từng khúc | ◻ | Nhỏ hơn 4,9–7,4×; giải nén cả file 17–21 ms | **Đo** | Vừa |
| 31 | Gọn file (11–14) rồi zstd | ✔ + ◻ | 117 → 12,6 MB, **9,3×** | **Đo** | Vừa |
| 32 | LZ4 cho dữ liệu dùng thường xuyên | ◻ | Nhỏ hơn 2,5×; giải nén 9 ms | **Đo** | Nhỏ |
| 33 | Chia khúc theo nội dung, mỗi khúc lưu một lần | ◻ | 11 phiên bản: **nhỏ hơn 45×** | **Đo** | Vừa |
| 34 | Tải từng đoạn qua HTTP như COG, PMTiles | ✔ | Tải 1,5% file để có mọi thuộc tính | **Đo** dung lượng, chưa đo mạng | Vừa |
| 35 | Kho không tính phí tải ra | ✔ | Bỏ khoản lớn nhất khi nhiều người đọc | *Bảng giá* [4] | Nhỏ |
| 36 | Giải nén gzip song song cho file `.gz` nhận được | ✔ | Tới 8,7 GB/giây trên 128 nhân | *Bài báo* [5] | Lớn |

### E. Ghi nhanh, nhiều người đọc cùng lúc

| # | Phương án | IFC | Hiệu quả | Cơ sở | Công sức |
|--:|---|:-:|---|---|---|
| 37 | Nhật ký: chỉ ghi thêm phần sửa | ◻ | Lưu nhanh hơn khoảng **250–290×** | **Đo** | Vừa |
| 38 | Gộp nhật ký vào `.ifc` khi rảnh hoặc khi xuất | ✔ | File IFC luôn trở lại đầy đủ | Ước | Nhỏ |
| 39 | Mỗi lần lưu là một phiên bản mới, đổi con trỏ trong một bước | ✔ | 4.631 lần mở trong lúc lưu 20 lần: **0 lỗi** | **Đo** | Nhỏ |
| 40 | Nhiều người đọc chung một vùng nhớ | ✔ | 1.000 luồng đọc: 22,7 triệu phần tử/giây, không tranh chấp | **Đo** | Đã có |
| 41 | Một người ghi, người đọc không bị chặn, như LMDB | ◻ | Không ai phải chờ ai | *LMDB* [6] | Vừa |
| 42 | Lưu theo lô: gom nhiều sửa vào một lần ghi đĩa | ◻ | Hợp với nhiều agent cùng sửa | Ước | Nhỏ |
| 43 | Chép khối không tốn đĩa (ReFS, APFS, Btrfs) | ✔ | Lưu bản mới mà không chép lại file | Ước | Vừa |
| 44 | Ghi `.ifc` song song nhiều đoạn | ✔ | Ước 2–4× khi ghi cả file | Ước | Vừa |

### F. Đọc lần đầu nhanh hơn

| # | Phương án | IFC | Hiệu quả | Cơ sở | Công sức |
|--:|---|:-:|---|---|---|
| 45 | Gộp chỉ mục bằng mọi nhân CPU | ✔ | 1,4× với file 582 MB | **Đo**, đã làm | Xong |
| 46 | Quét bằng SIMD kiểu simdjson | ✔ | Ước 1,5–2×; bộ nhớ sớm thành giới hạn | *Bài báo* [7] | Lớn |
| 47 | Vừa tải vừa lập chỉ mục | ✔ | Tải xong là đọc được | Đã có | Xong |
| 48 | Mở phần công trình trước, hình học sau | ✔ | Nhờ 14: dùng được sau 15,6 ms | **Đo** | Nhỏ |
| 49 | Phân tích bằng GPU | ✔ | 2–45 GB/giây với JSON; phải có card, tốn tiền | *NVIDIA* [8] | Lớn |
| 50 | Kho nhị phân riêng làm bản gốc, chỉ xuất IFC khi cần | ✖ | Nhanh nhất, nhưng khoá người dùng vào ifcnext | Ước | Rất lớn |

## Tiết kiệm bao nhiêu tiền

Giá tham khảo từ nguồn thứ cấp [4]: S3 khoảng 0,023 USD/GB/tháng, tải ra 0,09 USD/GB; R2 khoảng 0,015 USD/GB/tháng, tải ra miễn phí. Cần xem lại bảng giá chính thức trước khi quyết định.

| Tình huống | Hôm nay | Sau khi áp dụng |
|---|--:|--:|
| Lưu 1.000 mô hình 117 MB, mỗi mô hình 11 phiên bản, trên S3 | 29,6 USD/tháng | 0,66 USD/tháng (33) |
| 10.000 lượt đọc thuộc tính một mô hình, tải từ S3 | 105 USD | 1,6 USD (34) |
| Cùng số lượt đó trên R2 | 0 USD phí tải | 0 USD phí tải |

Phép tính chỉ gồm lưu trữ và phí tải ra, chưa tính phí từng yêu cầu và máy chủ. Con số 45× dựa trên 50 thuộc tính sửa mỗi phiên bản. File xuất lại từ Revit thường bị đánh số lại nên sẽ được ít hơn.

## Nên làm gì

**Một file `.ifc` sạch, cộng một file phụ tự dựng lại được.**

| Bước | Phương án | Được gì |
|---|---|---|
| 1 | 1, 3, 4, 22 | Mở lại nhanh hơn 100×. Ít việc nhất, không đổi gì ở file IFC |
| 2 | 21, 23 | Hỏi dữ liệu nhanh hơn 100× trên file lớn |
| 3 | 11–14, 48 | Lệnh `ifcnext optimize`: file nhỏ hơn 23–31%, vẫn là IFC |
| 4 | 37–39 | Lưu tức thì, nhiều người đọc không bị ảnh hưởng |
| 5 | 30, 33, 34 | Giảm tiền lưu trữ và tải |

Chưa nên làm: **49** (GPU) vì tốn tiền mà lần đọc đầu vốn đã nhanh, và **50** (định dạng riêng) vì đánh mất lợi thế lớn nhất của IFC là phần mềm nào cũng mở được.

### Rủi ro phải chấp nhận

- **Nhật ký (37):** trước khi gộp, phần mềm khác mở file `.ifc` sẽ thấy bản cũ. Phải gộp trước khi gửi cho ai.
- **File phụ cũ hơn file IFC:** luôn đối chiếu kích thước, thời gian và mã nội dung như chỉ mục hiện nay. Sai khác thì bỏ đi và dựng lại.
- **Kiểm tra từng ô (1):** chỉ mục hỏng chỉ lộ ra khi đọc tới, nên mọi chỗ đọc phải chịu được dữ liệu sai.
- **Đánh số lại (13):** số `#id` đổi, GlobalId giữ nguyên. Ai ghi nhớ `#id` ở ngoài phải chuyển sang GlobalId.
- **Trùng đuôi file:** chỉ mục hiện nay lưu với đuôi `.ifcx`, trong khi IFC5 bản alpha cũng dùng tên IFCx cho định dạng JSON của nó [9]. Nên đổi đuôi trước khi nhiều người dùng.

## Giới hạn của nghiên cứu

- Chỉ hai file Revit và một máy. Chưa thử file ArchiCAD, Tekla, file hạ tầng, ổ mạng hay lúc file chưa nằm trong bộ nhớ đệm.
- Bản gọn được kiểm bằng chính ifcnext: không lỗi, thuộc tính và 3D không đổi. **Chưa mở thử** bằng Revit, Solibri, IfcOpenShell hay bộ kiểm tra của buildingSMART.
- Các phép đo là bản thử nghiệm, chưa có trong ifcnext, trừ những dòng ghi "Đã có" hoặc "Xong". Bản gộp trùng còn chậm: 5,3 giây cho file 117 MB.
- Số 1.000 người đọc là 1.000 luồng trên một máy, không phải 1.000 máy qua mạng.
- Các nguồn được đọc qua kết quả tìm kiếm, chưa đọc trọn bài.

## Bước 1 đã làm

Đo việc mở file, tra một phần tử rồi đóng, lấy lần nhanh nhất:

| File | Quét lại | Từ cache | Nhanh hơn |
|---|--:|--:|--:|
| 23 MB | 17–18 ms | 0,27 ms | 62–68× |
| 117 MB | 41–42 ms | 0,33 ms | 124–129× |
| 582 MB | 241–248 ms | 0,32 ms | 764–789× |

Bản thử nghiệm ở trên đo 0,083 ms vì bỏ qua các bước kiểm tra mà bản thật phải có: đối chiếu file còn đúng bản cũ không, và đầu mục lục có nguyên vẹn không. Thời gian ở đây tính cả lúc đóng file, nên cột "Quét lại" lớn hơn số 24,9 ms ở trên.

## Bước 2 đã làm

Bảng tóm tắt nay có trong ifcnext. Số dưới đây tính cả mở file, hỏi rồi đóng:

| Câu hỏi | 23 MB | 34 MB | 117 MB | 582 MB |
|---|--:|--:|--:|--:|
| Lọc theo một thuộc tính | 45× | 97× | 95× (0,70 ms) | 22× |
| Gom theo tầng | 48× | 38× | 75× (0,65 ms) | 34× |
| Lọc tầng và tên | 35× | 8× | 21× (2,4 ms) | 70× |
| Xuất toàn bộ thuộc tính | 8× | 5× | 10× (8,3 ms) | 3× |

Bản thử nghiệm đạt 254–726× vì chỉ đọc bảng. Bản thật còn mở và đối chiếu file IFC (khoảng 0,3 ms), và trả lời đủ mọi loại câu hỏi với kết quả giống hệt cách đọc thẳng. File 582 MB là file tổng hợp, hầu như không có thuộc tính.

## Nguồn

1. [Speckle: Optimized IFC models for faster loading](https://speckle.systems/updates/optimized-ifc-models-for-faster-loading/) (số của nhà cung cấp)
2. [Phát hiện hình học giống nhau trong IFC](https://link.springer.com/10.1186/s40327-018-0061-x); xem thêm [IFCCompressor, 2015](https://yushen-liu.github.io/main/pdf/LiuYS_AIC15IFCCompressor.pdf)
3. [The FastLanes File Format](https://duckdb.org/library/fastlanes/); [BtrBlocks](https://www.cs.cit.tum.de:443/fileadmin/w00cfj/dis/papers/btrblocks.pdf); [Vortex](https://github.com/spiraldb/vortex)
4. [So sánh giá R2 và S3, 2026](https://tech-insider.org/cloudflare-r2-vs-s3-vs-backblaze-b2-2026); [Vantage](https://vantage.sh/blog/cloudflare-r2-aws-s3-comparison)
5. [Rapidgzip](https://arxiv.org/pdf/2308.08955); khung zstd đọc từng khúc: [zstd seekable format](https://fuchsia.googlesource.com/third_party/zstd/+/refs/tags/v1.3.7/contrib/seekable_format/zstd_seekable_compression_format.md)
6. [LMDB](https://en.wikipedia.org/wiki/Lightning_Memory-Mapped_Database)
7. [Parsing Gigabytes of JSON per Second](https://arxiv.org/abs/1902.08318)
8. [NVIDIA cuDF đọc JSON](https://developer.nvidia.com/blog/?p=75553)
9. [IFC5-development](https://raw.githubusercontent.com/buildingSMART/IFC5-development/main/README.md); [IFC5 và STEP](https://forums.buildingsmart.org/t/clarifying-the-role-of-ifc-step-spf-in-ifc5-and-its-relationship-with-modern-formats-like-json/6046)
10. Đọc từng đoạn qua HTTP: [COG](https://cogeo.org/in-depth.html), [PMTiles](https://docs.protomaps.com/pmtiles/). Quy tắc file STEP: [ISO 10303-21](https://en.wikipedia.org/wiki/ISO_10303-21)
