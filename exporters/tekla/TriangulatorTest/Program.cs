using System; using System.Collections.Generic; using System.Linq;
using Tekla.Structures.Geometry3d; using IfcNext.Tekla;
namespace Tekla.Structures.Geometry3d {
  public class Point { public double X,Y,Z; public Point(double x,double y,double z){X=x;Y=y;Z=z;} }
  public class Vector : Point { public Vector(double x,double y,double z):base(x,y,z){} }
}
class P {
  static double Area(List<Point> all, List<int> t) { double a=0; for(int i=0;i<t.Count;i+=3){var p=all[t[i]];var q=all[t[i+1]];var r=all[t[i+2]]; double ux=q.X-p.X,uy=q.Y-p.Y,uz=q.Z-p.Z,vx=r.X-p.X,vy=r.Y-p.Y,vz=r.Z-p.Z; double cx=uy*vz-uz*vy,cy=uz*vx-ux*vz,cz=ux*vy-uy*vx; a+=Math.Sqrt(cx*cx+cy*cy+cz*cz)/2;} return a; }
  static int Check(string name, List<List<Point>> loops, double expect) {
    var t = Triangulator.Triangulate(loops); var all = loops.SelectMany(l=>l).ToList(); double a = Area(all,t);
    bool ok = Math.Abs(a-expect) < 1e-6*Math.Max(1,expect);
    Console.WriteLine($"{name}: {t.Count/3} tris area {a} expected {expect} {(ok?"OK":"FAIL")}"); return ok?0:1;
  }
  static List<Point> R(params double[] xy) { var l=new List<Point>(); for(int i=0;i<xy.Length;i+=2) l.Add(new Point(xy[i],xy[i+1],5)); return l; }
  static int CheckLevels(string name, string z, string labels, double origin, string expect) {
    var got = string.Join(", ", GridLevels.Parse(z, labels, origin).Select(l => FormattableString.Invariant($"{l.name}={l.z}")));
    bool ok = got == expect;
    Console.WriteLine($"{name}: {got} {(ok?"OK":"FAIL, expected " + expect)}"); return ok?0:1;
  }
  static int Main() {
    int f=0;
    f+=Check("square", new(){R(0,0,10,0,10,10,0,10)}, 100);
    f+=Check("square cw", new(){R(0,0,0,10,10,10,10,0)}, 100);
    f+=Check("L concave", new(){R(0,0,10,0,10,2,2,2,2,10,0,10)}, 36);
    f+=Check("hole", new(){R(0,0,10,0,10,10,0,10), R(4,4,6,4,6,6,4,6)}, 96);
    f+=Check("two holes", new(){R(0,0,20,0,20,10,0,10), R(2,2,4,2,4,4,2,4), R(12,6,12,8,16,8,16,6)}, 200-4-8);
    // vertical face (XZ plane) with a hole: plate side
    var o = new List<Point>{new(0,3,0),new(10,3,0),new(10,3,5),new(0,3,5)}; var h = new List<Point>{new(1,3,1),new(1,3,2),new(2,3,2),new(2,3,1)};
    f+=Check("vertical with hole", new(){o,h}, 49);
    f+=Check("comb", new(){R(0,0,10,0,10,10,8,10,8,2,6,2,6,10,4,10,4,2,2,2,2,10,0,10)}, 68);

    f+=Check("hole touching diagonal", new(){R(0,0,10,0,10,10,0,10), R(4,4,6,4,6,6,4,6), R(1,1,2,1,2,2,1,2)}, 100-4-1);
    f+=Check("collinear holes", new(){R(0,0,30,0,30,10,0,10), R(2,4,4,4,4,6,2,6), R(12,4,14,4,14,6,12,6), R(22,4,24,4,24,6,22,6)}, 300-12);
    f+=Check("degenerate dup point", new(){R(0,0,10,0,10,0,10,10,0,10)}, 100);

    // the values of a new Tekla grid: absolute heights, as its labels say
    f+=CheckLevels("levels of a new grid", "0.00 6000.00 8000.00 9000.00", "+0 +6000 +8000 +9000", 0, "+0=0, +6000=6000, +8000=8000, +9000=9000");
    f+=CheckLevels("grid with an origin", "0 3600 7200", "L1 L2", 500, "L1=500, L2=4100, Level 2=7700");
    f+=CheckLevels("repeated levels", "0 3*3000 12000", "", 0, "Level 0=0, Level 1=3000, Level 2=6000, Level 3=9000, Level 4=12000");
    f+=CheckLevels("levels in any order", "3000 -1500 0", "A B C", 0, "B=-1500, C=0, A=3000");
    f+=CheckLevels("no levels", "", null, 0, "");
    return f;
  }
}
