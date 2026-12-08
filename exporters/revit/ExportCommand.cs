// Revit ribbon command: "Export IFC (ifcnext)". Asks for a file name, exports
// the elements visible in the active 3D view (or the whole model from other
// views) and reports the result. ifcnext.dll must sit next to this add-in.

using System;
using System.IO;
using System.Reflection;
using Autodesk.Revit.Attributes;
using Autodesk.Revit.DB;
using Autodesk.Revit.UI;
using IfcNext.Exporters;

namespace IfcNext.Revit
{
    [Transaction(TransactionMode.ReadOnly)]
    public class ExportCommand : IExternalCommand
    {
        public Result Execute(ExternalCommandData data, ref string message, ElementSet elements)
        {
            var uidoc = data.Application.ActiveUIDocument;
            if (uidoc == null) { message = "Open a project first."; return Result.Failed; }
            var doc = uidoc.Document;
            var dlg = new FileSaveDialog("IFC files (*.ifc)|*.ifc") { InitialFileName = Path.GetFileNameWithoutExtension(doc.Title) + ".ifc", Title = "Export IFC (ifcnext)" };
            if (dlg.Show() != ItemSelectionDialogResult.Confirmed) return Result.Cancelled;
            var path = ModelPathUtils.ConvertModelPathToUserVisiblePath(dlg.GetSelectedModelPath());

            var settings = new ExportSettings { View = doc.ActiveView is View3D v3 && !v3.IsTemplate ? v3 : null };
            try
            {
                var here = Path.GetDirectoryName(Assembly.GetExecutingAssembly().Location);
                IfcNextWriter.LoadFrom(Path.Combine(here, "ifcnext.dll"));
                ExportReport rep;
                string summary;
                using (var w = IfcNextWriter.Create(path, settings.Schema, settings.Units, null, RevitIfcExport.WriterOptions(doc, settings, data.Application.Application.VersionNumber)))
                {
                    rep = RevitIfcExport.Export(doc, w, settings);
                    summary = w.Call("finish", null);
                }
                var td = new TaskDialog("ifcnext IFC export") { MainInstruction = "Exported " + Path.GetFileName(path), MainContent = rep + (rep.Errors.Count > 0 ? "\n\n" + string.Join("\n", rep.Errors) : "") };
                td.ExpandedContent = summary;
                td.Show();
                return Result.Succeeded;
            }
            catch (Exception ex)
            {
                message = ex.Message;
                return Result.Failed;
            }
        }
    }

    /// <summary>Adds the ribbon button.</summary>
    public class App : IExternalApplication
    {
        public Result OnStartup(UIControlledApplication app)
        {
            var panel = app.CreateRibbonPanel("ifcnext");
            panel.AddItem(new PushButtonData("IfcNextExport", "Export IFC\n(ifcnext)", Assembly.GetExecutingAssembly().Location, typeof(ExportCommand).FullName)
            {
                ToolTip = "Export the model (or the active 3D view) to IFC4 with the ifcnext writer",
            });
            return Result.Succeeded;
        }

        public Result OnShutdown(UIControlledApplication app) => Result.Succeeded;
    }
}
