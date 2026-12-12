// Planar polygon triangulation (outer loop + holes) by hole bridging and ear
// clipping. Depends only on Tekla's Point / Vector types.

using System;
using System.Collections.Generic;
using System.Linq;
using Tekla.Structures.Geometry3d;

namespace IfcNext.Tekla
{
    public static class Triangulator
    {
        /// <summary>Triangulate a planar polygon (outer loop + holes, any orientation) into indices of the concatenated loops.</summary>
        public static List<int> Triangulate(List<List<Point>> loops)
        {
            var all = loops.SelectMany(l => l).ToList();
            var n = Normal(loops[0]);
            // project to the plane's dominant 2D axes
            int ax = Math.Abs(n.X) > Math.Abs(n.Y) && Math.Abs(n.X) > Math.Abs(n.Z) ? 0 : Math.Abs(n.Y) > Math.Abs(n.Z) ? 1 : 2;
            double flip = (ax == 0 ? n.X : ax == 1 ? n.Y : n.Z) < 0 ? -1 : 1;
            Func<Point, (double x, double y)> p2 = p => ax == 0 ? (p.Y * flip, p.Z) : ax == 1 ? (p.Z * flip, p.X) : (p.X * flip, p.Y);
            var pts = all.Select(p2).ToList();
            // index rings; outer CCW, holes CW (in projected coordinates)
            var rings = new List<List<int>>();
            int o = 0;
            foreach (var l in loops) { rings.Add(Enumerable.Range(o, l.Count).ToList()); o += l.Count; }
            Orient(rings[0], pts, true);
            for (int i = 1; i < rings.Count; i++) Orient(rings[i], pts, false);
            var poly = rings[0];
            // bridge holes, rightmost first
            var pending = rings.Skip(1).OrderByDescending(r => r.Max(i => pts[i].x)).ToList();
            while (pending.Count > 0)
            {
                var h = pending[0];
                pending.RemoveAt(0);
                int hi = h.OrderByDescending(i => pts[i].x).First();
                int best = -1;
                double bd = double.MaxValue;
                for (int k = 0; k < poly.Count; k++)
                {
                    int c = poly[k];
                    double d = Sq(pts[c].x - pts[hi].x) + Sq(pts[c].y - pts[hi].y);
                    if (d < bd && Visible(pts, poly, h, pending, hi, c)) { bd = d; best = k; }
                }
                if (best < 0) best = 0;
                int hs = h.IndexOf(hi);
                var bridged = new List<int>();
                bridged.AddRange(poly.Take(best + 1));
                for (int k = 0; k <= h.Count; k++) bridged.Add(h[(hs + k) % h.Count]);
                bridged.Add(poly[best]);
                bridged.AddRange(poly.Skip(best + 1));
                poly = bridged;
            }
            // ear clipping
            var tris = new List<int>();
            var v = new List<int>(poly);
            int guard = 0;
            while (v.Count > 3 && guard++ < 100000)
            {
                bool clipped = false;
                for (int i = 0; i < v.Count; i++)
                {
                    int a = v[(i + v.Count - 1) % v.Count], b = v[i], c = v[(i + 1) % v.Count];
                    if (Cross(pts[a], pts[b], pts[c]) <= 1e-12) continue;
                    bool inside = false;
                    foreach (var q in v)
                        if (q != a && q != b && q != c && pts[q] != pts[a] && pts[q] != pts[b] && pts[q] != pts[c] && In(pts[q], pts[a], pts[b], pts[c])) { inside = true; break; }
                    if (inside) continue;
                    tris.Add(a); tris.Add(b); tris.Add(c);
                    v.RemoveAt(i);
                    clipped = true;
                    break;
                }
                if (!clipped) { // degenerate input: fan the rest
                    for (int i = 1; i + 1 < v.Count; i++) { tris.Add(v[0]); tris.Add(v[i]); tris.Add(v[i + 1]); }
                    v.Clear();
                }
            }
            if (v.Count == 3) tris.AddRange(v);
            return tris;
        }

        static double Sq(double x) => x * x;
        static double Cross((double x, double y) a, (double x, double y) b, (double x, double y) c) => (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        static bool In((double x, double y) p, (double x, double y) a, (double x, double y) b, (double x, double y) c) => Cross(a, b, p) >= 0 && Cross(b, c, p) >= 0 && Cross(c, a, p) >= 0;

        static void Orient(List<int> ring, List<(double x, double y)> pts, bool ccw)
        {
            double area = 0;
            for (int i = 0; i < ring.Count; i++) { var a = pts[ring[i]]; var b = pts[ring[(i + 1) % ring.Count]]; area += a.x * b.y - b.x * a.y; }
            if ((area > 0) != ccw) ring.Reverse();
        }

        /// <summary>Can the bridge from hole vertex `from` to `to` be drawn without crossing
        /// any edge, touching another vertex, or running through a hole?</summary>
        static bool Visible(List<(double x, double y)> pts, List<int> poly, List<int> hole, List<List<int>> others, int from, int to)
        {
            var a = pts[from]; var b = pts[to];
            double len2 = Sq(b.x - a.x) + Sq(b.y - a.y);
            if (len2 <= 0) return false;
            var rings = new List<List<int>> { poly, hole };
            rings.AddRange(others);
            foreach (var ring in rings)
            {
                for (int i = 0; i < ring.Count; i++)
                {
                    int c = ring[i], d = ring[(i + 1) % ring.Count];
                    // another vertex lying on the bridge
                    var pc = pts[c];
                    if (pc != a && pc != b)
                    {
                        double t = ((pc.x - a.x) * (b.x - a.x) + (pc.y - a.y) * (b.y - a.y)) / len2;
                        if (t > 0 && t < 1 && Math.Abs(Cross(a, b, pc)) <= 1e-9 * len2) return false;
                    }
                    if (pts[c] == a || pts[d] == a || pts[c] == b || pts[d] == b) continue;
                    if (Cross(a, b, pts[c]) * Cross(a, b, pts[d]) < 0 && Cross(pts[c], pts[d], a) * Cross(pts[c], pts[d], b) < 0) return false;
                }
            }
            // the bridge must not run through the hole itself (or another one)
            var mid = ((a.x + b.x) / 2, (a.y + b.y) / 2);
            foreach (var ring in new[] { hole }.Concat(others))
                if (Inside(mid, ring, pts)) return false;
            return true;
        }

        static bool Inside((double x, double y) p, List<int> ring, List<(double x, double y)> pts)
        {
            bool inside = false;
            for (int i = 0, j = ring.Count - 1; i < ring.Count; j = i++)
            {
                var a = pts[ring[i]]; var b = pts[ring[j]];
                if ((a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x) inside = !inside;
            }
            return inside;
        }

        static Vector Normal(List<Point> l)
        {
            double x = 0, y = 0, z = 0; // Newell
            for (int i = 0; i < l.Count; i++)
            {
                var a = l[i]; var b = l[(i + 1) % l.Count];
                x += (a.Y - b.Y) * (a.Z + b.Z); y += (a.Z - b.Z) * (a.X + b.X); z += (a.X - b.X) * (a.Y + b.Y);
            }
            return new Vector(x, y, z);
        }
    }
}
