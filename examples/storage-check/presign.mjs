import { presign } from "./storage-mock.mjs";
const [key, secs] = process.argv.slice(2);
process.stdout.write(presign("http://127.0.0.1:9200", "bim", key, +(secs ?? 900)));
