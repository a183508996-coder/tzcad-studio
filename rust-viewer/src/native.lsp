(progn
  (defun tzexplode (e depth / tail data children child flat ok part)
    (if (wcmatch (cdr (assoc 0 (entget e))) "TCH*")
      (if (< depth 5)
        (progn
          (setq tail (entlast))
          (command-s "_.EXPLODE" (ssadd e) "")
          (while (setq tail (entnext tail))
            (setq data (entget tail))
            (if (= (cdr (assoc 410 data)) "Model")
              (setq children (cons tail children))))
          (setq ok (and children (not (entget e))))
          (foreach child (reverse children)
            (setq part (tzexplode child (1+ depth)))
            (if part (setq flat (append flat part)) (setq ok nil)))
          (if ok flat))
        nil)
      (list (cdr (assoc 5 (entget e))))))
  (defun tzrecover (h / original array clone handles)
    (setq original (handent h))
    (if (and original (wcmatch (cdr (assoc 0 (entget original))) "TCH*"))
      (progn
        (setq array (vlax-make-safearray vlax-vbObject '(0 . 0)))
        (vlax-safearray-put-element array 0 (vlax-ename->vla-object original))
        (setq clone (car (vlax-safearray->list
          (vlax-variant-value (vla-CopyObjects tzd array (vla-get-ModelSpace tzd))))))
        (setq handles (tzexplode (vlax-vla-object->ename clone) 0))
        (if handles
          (write-line
            (strcat h (apply 'strcat (mapcar '(lambda (id) (strcat " " id)) handles)))
            tzf))))
    (princ)))
