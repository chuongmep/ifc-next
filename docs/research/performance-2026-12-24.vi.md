# Báo cáo hiệu suất: trước và sau

Ngày 24/12/2026. So bản gốc (commit `550b8ac`) với bản trong nhánh `perf/cache-queries-edits`.

> **Cập nhật cùng ngày:** xuất Excel, CSV và NDJSON đã chạy song song, và viewer đã được đo lại sau khi sửa lỗi bộ nhớ đệm. Các bảng dưới đây là số đo trước hai việc đó; số mới ở [cuối bài](#cập-nhật-xuất-dữ-liệu-và-viewer).

## Tóm tắt

- **Hỏi dữ liệu và mở lại file:** cả lệnh nhanh hơn 3–30 lần, trong đó 10 ms là thời gian khởi động chương trình.
- **Sửa nhiều chỗ theo GlobalId:** từ 34 giây còn 0,3 giây.
- **Bộ nhớ khi hỏi dữ liệu:** giảm 5–114 lần.
- **Viewer:** lần bấm đầu xem thuộc tính nhanh hơn 1,3–2,9 lần. Phần còn lại gần như không đổi.
- **Câu hỏi đầu tiên trên mỗi file:** gần bằng bản gốc với file Revit (chênh −19 đến +37 ms), sau khi bảng tóm tắt được tạo ở phía sau. Lần mở đầu trong viewer chậm hơn khoảng 9–15%.
- **Kết quả không đổi:** mọi câu trả lời đem so đều giống bản gốc.

## Dòng lệnh

Thời gian của cả lệnh, tính bằng ms, trước → sau. Bản mới đã có cache.

| Lệnh | 23 MB | 35 MB | 117 MB | 583 MB |
|---|--:|--:|--:|--:|
| Thông tin file | 38 → 14 | 42 → 12 | 73 → 12 | 318 → 11 |
| Đếm tường | 43 → 14 | 37 → 13 | 66 → 11 | 324 → 11 |
| Lọc theo thuộc tính | 48 → 14 | 109 → 13 | 91 → 14 | 398 → 19 |
| Gom theo tầng | 39 → 14 | 77 → 17 | 91 → 14 | 1.398 → 47 |
| Cộng khối lượng theo kiểu | 49 → 13 | 136 → 15 | 112 → 15 | 880 → 94 |
| Xuất mọi đối tượng (NDJSON) | 54 → 27 | 238 → 154 | 166 → 89 | 1.647 → 1.270 |
| Cây công trình | 34 → 16 | 109 → 96 | 113 → 67 | 322 → 11 |
| Kiểm tra cú pháp | 49 → 37 | 58 → 41 | 123 → 99 | 596 → 430 |
| Xuất GLB | 100 → 85 | 151 → 123 | 329 → 319 | 4.038 → 4.156 |
| Xuất Excel | 262 → 216 | 3.480 → 3.275 | 932 → 801 | 6.875 → 6.435 |

Khởi động chương trình mất khoảng 10 ms ở cả hai bản, nên 11–14 ms gần như là mức thấp nhất của một lệnh. Trong SDK và máy chủ không có 10 ms này: mở file 117 MB, tra một phần tử rồi đóng mất 0,33 ms thay vì 41 ms.

## Sửa file

File Revit 117 MB, tính cả ghi ra file mới.

| Việc | Trước | Sau | Nhanh hơn |
|---|--:|--:|--:|
| 9.559 thuộc tính theo GlobalId | 34.224 ms | 300 ms | **114×** |
| Xoá lần lượt 200 cấu kiện | 6.885 ms | 234 ms | **29×** |
| 100 tường mới, xen kẽ 100 lần sửa | 794 ms | 294 ms | 2,7× |
| 9.559 thuộc tính theo số `#id` | 607 ms | 290 ms | 2,1× |
| 1.126 thuộc tính của tường | 273 ms | 243 ms | 1,1× |
| 2.000 tường mới | 327 ms | 306 ms | 1,1× |
| Đổi một tên | 223 ms | 235 ms | không đổi |

Mỗi lần lưu vẫn ghi lại cả file, mất khoảng 0,2 giây. Vì vậy sửa một chỗ không nhanh hơn. Đây là việc của bước nhật ký chỉnh sửa, chưa làm.

## Bộ nhớ

Mức cao nhất khi chạy lệnh, MB, trước → sau.

| Lệnh | 23 MB | 35 MB | 117 MB | 583 MB |
|---|--:|--:|--:|--:|
| Thông tin file | 41 → 7 | 51 → 7 | 148 → 7 | 784 → 7 |
| Gom theo tầng | 40 → 8 | 61 → 9 | 149 → 8 | 786 → 45 |
| Xuất mọi đối tượng | 46 → 15 | 122 → 76 | 167 → 32 | 784 → 174 |
| Xuất GLB | 82 → 82 | 90 → 90 | 304 → 307 | 2.218 → 2.216 |

## Viewer

Đo trong trình duyệt Chromium, 20 luồng, ms, trước → sau.

| Việc | 23 MB | 35 MB | 117 MB |
|---|--:|--:|--:|
| Mở lần đầu, hiện hình đầu tiên | 311 → 342 | 279 → 278 | 411 → 442 |
| Mở lần đầu, hiện đủ hình | 326 → 366 | 328 → 377 | 725 → 788 |
| Mở lại | 4 → 15 | 4 → 12 | 5 → 13 |
| **Bấm đầu tiên xem thuộc tính** | 113 → 59 | 165 → 128 | 280 → 98 |
| Lọc theo thuộc tính | 25 → 26 | 270 → 272 | 72 → 72 |
| Bảng dữ liệu | 40 → 40 | 511 → 518 | 182 → 176 |

- **Treo khi mở:** 7/204 lần trước khi sửa, 0/2.000 lần sau khi sửa.
- **Mở chậm hơn một chút** vì có thêm việc kiểm tra file có bị đổi không và lưu bản không hình học.

## Cái giá phải trả

**Câu hỏi đầu tiên không còn phải chờ tạo bảng tóm tắt.** Chương trình trả lời trước, rồi một tiến trình riêng tạo bảng cho các câu sau (ms, số ở giữa của 7 lần):

| Câu hỏi đầu tiên | Bản gốc | Lúc phải chờ bảng | Hiện tại | Hỏi lại khi đã có bảng |
|---|--:|--:|--:|--:|
| 23 MB, gom theo tầng | 44 | 109 | **81** | 28 |
| 23 MB, lọc theo thuộc tính | 62 | 100 | **83** | 29 |
| 35 MB, gom theo tầng | 95 | 570 | **87** | 38 |
| 35 MB, lọc theo thuộc tính | 133 | 542 | **168** | 34 |
| 117 MB, gom theo tầng | 121 | 286 | **122** | 32 |
| 117 MB, lọc theo thuộc tính | 99 | 264 | **120** | 29 |
| 583 MB, gom theo tầng | 1.313 | 1.982 | **556** | 70 |
| 583 MB, lọc theo thuộc tính | 385 | 1.876 | **469** | 39 |

- Máy bận hơn lúc đo các bảng ở trên, nên chỉ so các cột trong cùng bảng này. Dòng cuối lấy từ lượt đo trước đó.
- Phần chậm còn lại là lưu chỉ mục và khởi động tiến trình phụ.
- Bảng sẵn sàng sau khoảng 0,1 giây (23 MB), 0,25 giây (117 MB), 0,5 giây (35 MB), 2 giây (583 MB). Trong lúc đó vẫn hỏi được, chương trình đọc thẳng từ mô hình.
- Tiến trình phụ chỉ dùng một nửa số nhân, ưu tiên thấp, xong thì tự tắt. Nó cần bộ nhớ khoảng gấp đôi file (117 MB: 145 MB; 583 MB: 1,26 GB), nên file trên 2 GB không có bảng.
- Đã ghi đè hoặc xoá file ngay trong lúc tạo bảng 120 lần: không lần nào trả lời sai, không lần nào bị chặn ghi.
- Script dùng SDK mà thoát ngay sau một câu hỏi thì không kịp để lại bảng. `ifcnext index` tạo sẵn cả chỉ mục và bảng.

**Dung lượng cache:** 5,9 MB cho file 23 MB, 11 MB cho file 35 MB, 16 MB cho file 117 MB, 223 MB cho file 583 MB. ifcnext tự dọn khi gần đầy. File chương trình lớn thêm 0,4 MB.

## Nên cải thiện tiếp

1. **Nhật ký chỉnh sửa**, để lưu một thay đổi không phải ghi lại cả file.
2. **Đưa bảng tóm tắt vào viewer**, để lọc và bảng dữ liệu nhanh hơn. Hiện phần này chưa cải thiện.

## Cách đo

- Windows 11, CPU 20 luồng, SSD, file đã nằm trong bộ nhớ đệm của hệ điều hành. Hai bản chạy xen kẽ, lấy số ở giữa của 5–9 lần. Riêng bản gốc ở hai phép sửa rất chậm chỉ chạy 1 lần.
- File 23, 35 và 117 MB là mô hình Revit. File 583 MB được tạo tự động, 9,2 triệu phần tử và hầu như không có thuộc tính.
- Câu trả lời dạng chữ được so từng byte. File sau khi sửa được so sau khi bỏ GlobalId mới và thời gian. Lệnh xuất GLB, Excel và thông tin file chỉ so mã kết thúc; GLB đã được so từng byte ở lần kiểm tra trước.
- Chưa đo trên Linux, macOS, ổ mạng hay khi file chưa nằm trong bộ nhớ đệm.

## Cập nhật: xuất dữ liệu và viewer

**Xuất dữ liệu** dùng hết số nhân (20 luồng), nội dung file không đổi:

| Việc | Trước | Sau | Nhanh hơn |
|---|--:|--:|--:|
| Excel, 35 MB, 281.000 giá trị thuộc tính | 3,3 s | 0,6 s | 5,5× |
| Excel, 583 MB, 1,2 triệu dòng | 7,0 s | 1,6 s | 4,4× |
| CSV mọi đối tượng, 583 MB | 2,0 s | 0,7 s | 2,9× |

**Viewer** so với bản 0.6.0 đã phát hành, Chrome, 20 luồng, cùng cách phục vụ file, số ở giữa của 7 lần, ms:

| Model | Hiện đủ hình, lần đầu | Hiện đủ hình, mở lại |
|---|--:|--:|
| 6 MB | 421 → 421 | 112 → 135 |
| 19 MB | 476 → 451 | 98 → 83 |
| 23 MB | 576 → 574 | 116 → 149 |
| 117 MB | 1.446 → 1.311 | 610 → 593 |

- Gần như ngang nhau. Số đo dao động nhiều giữa các lượt, nên chênh vài chục ms chưa nói lên điều gì.
- Lần bấm đầu xem thuộc tính dao động quá nhiều ở lượt này (18 → 113 ms, còn lượt trước 196 → 19 ms trên cùng file 117 MB), nên **chưa khẳng định được** mức cải thiện nêu ở bảng Viewer phía trên.
- File 1 GB (1,46 triệu đối tượng, đo một lần): hiện hình sau 5,7 giây, xong sau 11,3 giây, mở lại 0,17 giây.
